//! Carrying runs out: a process per run ([`super::apart`]), started by a driver that ticks every
//! second and finds queued rows.
//!
//! One process per run rather than a step-mover like the workflow driver's, because a step here
//! is a child process whose output must be read as it comes, and a `manual` step is the only
//! one that waits on anything but a process. It moves each step as a conditional row move, so a
//! cancel from `ys` is seen between steps, and while a step runs its process is looked at every
//! quarter second for the same.
//!
//! Whoever carries a run out holds a lock of the run's own ([`RunLock`]) for as long as it lives. A
//! run found `running` with nobody holding it was interrupted; any other is left alone, whoever
//! started it. That is what lets a run go on while the program that has the profile changes.
//!
//! What a window should know is read from the rows and the output files, by whoever has one
//! ([`super::progress`]). Nothing here tells anybody anything.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::apart;
use super::exec::{self, Context, StepEnd, Stop, Vars, Watch};
use super::{Action, Phase, Step, Test};
use crate::env::ShellEnv;
use crate::error::IpcResult;
use crate::presence;
use crate::store::{now_ms, StepChange, Store, TestRunRow};
use crate::workflow::runs::Place;

/// Ended runs older than this are removed, with their output folders.
pub const KEEP_RUNS_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What a run's end says when the process carrying it out went before it was over.
pub const INTERRUPTED: &str = "Yardsort stopped during the run.";

/// Where runs keep their output, under the data directory.
pub fn runs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("test-runs")
}

/// How often old runs are looked for after the first tick, so a shorter retention set while
/// the app runs takes effect that day.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Held by whoever carries a run out. The operating system lets it go when the process ends,
/// however it ends.
struct RunLock {
    _file: File,
}

impl RunLock {
    /// Take the run's lock. None when somebody carries it out.
    fn take(data_dir: &Path, run_id: &str) -> std::io::Result<Option<Self>> {
        let path = runs_dir(data_dir).join(run_id).join("run.lock");
        Ok(presence::try_alone(&path)?.map(|file| Self { _file: file }))
    }

    /// Take it to keep. It can look held for an instant when nobody has it: by a driver asking, or
    /// by a program some thread there is just starting, which has the file until it runs.
    fn keep(data_dir: &Path, run_id: &str) -> std::io::Result<Option<Self>> {
        let asked = Instant::now();
        loop {
            let lock = Self::take(data_dir, run_id)?;
            if lock.is_some() || asked.elapsed() > Duration::from_secs(1) {
                return Ok(lock);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// What a driver keeps between ticks. Whoever has the profile holds one.
#[derive(Default)]
pub struct Driver {
    going: Mutex<HashMap<String, Going>>,
    /// Runs whose process went without taking them: they are carried out in this one.
    refused: Mutex<HashSet<String>>,
    /// Carry every run out in this process. For tests, whose executable is not Yardsort's.
    here: bool,
    pruned_at: Mutex<Option<Instant>>,
    /// The runs that were active at the last tick. One that is gone since was ended from
    /// outside, by its own process or by `ys test cancel`, which is a change too.
    active: Mutex<HashSet<String>>,
}

/// A run this driver started.
enum Going {
    Apart(Child),
    Here(JoinHandle<()>),
}

impl Going {
    fn ended(&mut self) -> bool {
        match self {
            Self::Apart(child) => !matches!(child.try_wait(), Ok(None)),
            Self::Here(thread) => thread.is_finished(),
        }
    }
}

impl Driver {
    pub fn new() -> Self {
        Self::default()
    }

    /// A driver that carries runs out on threads of this process, and they end with it.
    pub fn in_this_process() -> Self {
        Self {
            here: true,
            ..Self::default()
        }
    }

    /// Start every queued run that is not going yet, and notice what ended. True when a run
    /// started, ended or was found interrupted, so whoever shows runs knows to look again.
    ///
    /// The first tick, and one a day after it, removes old runs.
    pub fn tick(&self, store: &Store, data_dir: &Path, env: &Arc<ShellEnv>) -> IpcResult<bool> {
        let mut touched = false;
        let mut going = self.going.lock().unwrap_or_else(PoisonError::into_inner);
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        going.retain(|id, run| {
            if !run.ended() {
                return true;
            }
            touched = true;
            if matches!(run, Going::Apart(_)) {
                refused.insert(id.clone());
            }
            false
        });
        for run in store.active_test_runs()? {
            if run.status == "running" && !going.contains_key(&run.id) {
                touched |= end_if_interrupted(store, data_dir, &run.id)?;
            }
        }
        {
            let mut pruned_at = self
                .pruned_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if pruned_at.is_none_or(|at| at.elapsed() >= PRUNE_EVERY) {
                prune(store, data_dir);
                *pruned_at = Some(Instant::now());
            }
        }
        let runs = store.active_test_runs()?;
        for run in runs.iter().filter(|run| run.status == "queued") {
            if going.contains_key(&run.id) {
                continue;
            }
            match self.start(data_dir, &run.id, env, refused.contains(&run.id)) {
                Ok(Some(started)) => {
                    going.insert(run.id.clone(), started);
                    touched = true;
                }
                // Another program's process has it, and is about to say so.
                Ok(None) => {}
                Err(error) => eprintln!("smoke tests: cannot start run {}: {error}", run.id),
            }
        }
        let ids: HashSet<String> = runs.into_iter().map(|run| run.id).collect();
        refused.retain(|id| ids.contains(id));
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        touched |= *active != ids;
        *active = ids;
        Ok(touched)
    }

    /// Start one queued run: in a process of its own, or in this one when that cannot be, which
    /// is how every run was carried out once. It then ends with this process.
    fn start(
        &self,
        data_dir: &Path,
        run_id: &str,
        env: &Arc<ShellEnv>,
        refused: bool,
    ) -> std::io::Result<Option<Going>> {
        if RunLock::take(data_dir, run_id)?.is_none() {
            return Ok(None);
        }
        if !self.here && !refused {
            match apart::spawn(data_dir, run_id, env) {
                Ok(child) => return Ok(Some(Going::Apart(child))),
                Err(error) => eprintln!(
                    "smoke tests: run {run_id} ends with this process, as it cannot have its \
                     own: {error}"
                ),
            }
        }
        let job = Job {
            data_dir: data_dir.to_path_buf(),
            run_id: run_id.to_owned(),
            env: Arc::clone(env),
        };
        std::thread::Builder::new()
            .name(format!("smoke-{}", crate::memory::short_id(run_id)))
            .spawn(move || carry_out(&job))
            .map(|thread| Some(Going::Here(thread)))
    }

    /// Wait for every run this driver started to end. For tests.
    pub fn join(&self) {
        let going: Vec<Going> = self
            .going
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .map(|(_, run)| run)
            .collect();
        for run in going {
            match run {
                Going::Apart(mut child) => {
                    let _ = child.wait();
                }
                Going::Here(thread) => {
                    let _ = thread.join();
                }
            }
        }
    }
}

/// A run found `running` that nobody carries out was interrupted: it is ended, and the processes
/// it left are killed if they are still the same processes. That is every `start` server, and a
/// `browser` step that was running, whose browser outlives the run's process on Unix. True when it
/// was.
fn end_if_interrupted(store: &Store, data_dir: &Path, run_id: &str) -> IpcResult<bool> {
    let lock = RunLock::take(data_dir, run_id).unwrap_or_else(|error| {
        eprintln!("smoke tests: cannot tell whether run {run_id} goes on: {error}");
        None
    });
    // With the lock in hand the row is final: whoever carried the run out ended it before
    // letting go, or never will.
    if lock.is_none() || !store.end_interrupted_test_run(run_id, INTERRUPTED)? {
        return Ok(false);
    }
    for step in store.test_steps(run_id)? {
        if step.action != "start" && step.action != "browser" {
            continue;
        }
        let outputs = step.outputs();
        let (Some(pid), Some(print)) = (
            outputs.get("pid").and_then(|p| p.parse::<u32>().ok()),
            outputs.get("process"),
        ) else {
            continue;
        };
        if crate::process::kill_orphan(pid, print) {
            eprintln!(
                "smoke tests: stopped `{}` of run {}, left running when Yardsort stopped",
                step.step_id,
                crate::memory::short_id(run_id)
            );
        }
    }
    Ok(true)
}

/// Remove ended runs older than each project keeps them for — [`KEEP_RUNS_FOR`] unless the
/// project's settings say — and their output folders; and any output folder whose run is gone
/// already, however that happened.
pub fn prune(store: &Store, data_dir: &Path) {
    let now = now_ms();
    let default_before = now - i64::try_from(KEEP_RUNS_FOR.as_millis()).unwrap_or(i64::MAX);
    let mut ages: Vec<(Option<String>, i64)> = vec![(None, default_before)];
    match store.test_settings_by_project() {
        Ok(projects) => ages.extend(projects.into_iter().map(|(id, settings)| {
            let keep = i64::from(settings.keep_days) * 24 * 60 * 60 * 1000;
            (Some(id), now.saturating_sub(keep))
        })),
        Err(error) => eprintln!("smoke tests: cannot read the projects' settings: {error}"),
    }
    for (project_id, before) in ages {
        match store.prune_test_runs(project_id.as_deref(), before) {
            Ok(gone) => {
                for (_, output_dir) in gone {
                    if let Some(dir) = output_dir {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
            }
            Err(error) => eprintln!("smoke tests: cannot prune old runs: {error}"),
        }
    }
    let Ok(kept) = store.test_runs(None, usize::MAX) else {
        return;
    };
    let ids: HashSet<String> = kept.into_iter().map(|run| run.id).collect();
    let Ok(folders) = std::fs::read_dir(runs_dir(data_dir)) else {
        return;
    };
    for folder in folders.flatten() {
        let name = folder.file_name().to_string_lossy().into_owned();
        if !ids.contains(&name) {
            let _ = std::fs::remove_dir_all(folder.path());
        }
    }
}

/// What carrying a run out takes.
pub(super) struct Job {
    pub(super) data_dir: PathBuf,
    pub(super) run_id: String,
    pub(super) env: Arc<ShellEnv>,
}

/// A `start` step's process, the files it writes, and whether it has been seen to end.
struct Server {
    started: exec::Started,
    ended: Option<String>,
}

/// What the runner tells a step while it runs: whether to stop, and why. Checked against the
/// store — a cancel from another process — and against the clock.
struct Watching<'a> {
    store: &'a Store,
    run_id: &'a str,
    deadline: Instant,
    servers: &'a Mutex<Vec<Server>>,
    /// Teardown steps are not stopped by a cancel or the run's limit: they are what makes a
    /// stopped run leave nothing behind.
    teardown: bool,
    /// The store is asked at most this often.
    last_asked: Mutex<Instant>,
    cancelled: AtomicBool,
}

impl Watch for Watching<'_> {
    fn stop(&self) -> Option<Stop> {
        if self.teardown {
            // A server that writes past the cap is stopped in the teardown too; nothing else
            // stops a teardown.
            let _ = self.police_servers();
            return None;
        }
        if self.cancelled.load(Ordering::Relaxed) {
            return Some(Stop::Cancelled);
        }
        {
            let mut asked = self
                .last_asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if asked.elapsed() >= Duration::from_millis(250) {
                *asked = Instant::now();
                if self
                    .store
                    .test_run_cancel_requested(self.run_id)
                    .unwrap_or(false)
                {
                    self.cancelled.store(true, Ordering::Relaxed);
                    return Some(Stop::Cancelled);
                }
            }
        }
        if Instant::now() >= self.deadline {
            return Some(Stop::RunTimedOut);
        }
        self.police_servers()
    }

    fn browser_launched(&self, step_id: &str, pid: u32, fingerprint: Option<&str>) {
        // Put the pid and fingerprint on the step now, while it is still `running`, so a restart
        // after a crash can find and kill the browser (see `recover`). The step's own end
        // replaces these outputs with its url/title, by which time the browser is gone.
        let mut outputs = BTreeMap::new();
        outputs.insert("pid".to_owned(), pid.to_string());
        if let Some(print) = fingerprint {
            outputs.insert("process".to_owned(), print.to_owned());
        }
        let outputs = serde_json::to_string(&outputs).unwrap_or_else(|_| "{}".to_owned());
        let _ = self.store.move_test_step(
            self.run_id,
            step_id,
            &["running"],
            &StepChange {
                to: "running",
                exit: None,
                outputs: Some(&outputs),
                note: None,
                screenshots: None,
            },
        );
    }
}

impl Watching<'_> {
    /// Look at every server still going: one that ended is the run's end, and one that wrote
    /// past the output cap is stopped and is the run's end too. The cap holds while another
    /// step runs and while a `manual` step waits, which may be a long time.
    fn police_servers(&self) -> Option<Stop> {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        for server in servers.iter_mut() {
            if server.ended.is_some() {
                continue;
            }
            if let Ok(Some(status)) = server.started.group.try_wait() {
                let exit = status
                    .code()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "a signal".to_owned());
                server.ended = Some(exit.clone());
                return Some(Stop::ServerExited {
                    step_id: server.started.step_id.clone(),
                    exit,
                });
            }
            let size = |path: &Path| std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            if size(&server.started.stdout) > exec::MAX_OUTPUT_BYTES
                || size(&server.started.stderr) > exec::MAX_OUTPUT_BYTES
            {
                server.started.group.kill_tree();
                server.ended = Some("too much output".to_owned());
                return Some(Stop::ServerOutputCapped {
                    step_id: server.started.step_id.clone(),
                });
            }
        }
        None
    }
}

/// How a phase ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PhaseEnd {
    Passed,
    Failed,
    Stopped(Stop),
    /// The run ended from outside: nothing more of it happens.
    Gone,
}

/// Carry out one queued run, from here to its end. Does nothing when somebody already does.
pub(super) fn carry_out(job: &Job) {
    // Held to the end of this function, past everything the run leaves being put away.
    let _lock = match RunLock::keep(&job.data_dir, &job.run_id) {
        Ok(Some(lock)) => lock,
        Ok(None) => return,
        Err(error) => {
            eprintln!("smoke tests: run {}: cannot lock it: {error}", job.run_id);
            return;
        }
    };
    let store = match Store::open(&job.data_dir.join("yardsort.db")) {
        Ok(store) => store,
        Err(error) => {
            eprintln!(
                "smoke tests: run {}: cannot open the store: {error}",
                job.run_id
            );
            return;
        }
    };
    if let Err(error) = run(&store, job) {
        eprintln!("smoke tests: run {}: {}", job.run_id, error.message);
    }
}

/// What a run leaves until it is over, and what happens to it however the run ends: the
/// servers are stopped and the scratch folder removed, and a run that could not be seen to
/// the end of — a store error, a panic — is ended as errored rather than left `running`,
/// with a reason better than the one a driver would find for it later.
struct Leftovers<'a> {
    store: &'a Store,
    run_id: &'a str,
    servers: Mutex<Vec<Server>>,
    scratch: PathBuf,
    /// What to say if the run is still running at the end.
    unfinished: Option<String>,
}

impl Leftovers<'_> {
    /// Stop every server and remove the scratch folder. Done once; the guard does it if the
    /// run did not get here.
    fn clear(&mut self) {
        for server in self
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            let mut server = server;
            server.started.group.kill_tree();
        }
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

impl Drop for Leftovers<'_> {
    fn drop(&mut self) {
        self.clear();
        let why = self
            .unfinished
            .clone()
            .unwrap_or_else(|| "Yardsort could not see the run through.".to_owned());
        let running = self
            .store
            .test_run(self.run_id)
            .ok()
            .flatten()
            .is_some_and(|run| run.status == "running");
        if running {
            // The step the thread was on, if any, is failed with the reason; the rest is
            // skipped, the teardown's too, as nothing will run it.
            if let Ok(steps) = self.store.test_steps(self.run_id) {
                for step in steps {
                    if matches!(step.status.as_str(), "running" | "waiting") {
                        let _ = mark(
                            self.store,
                            self.run_id,
                            &step.step_id,
                            &["running", "waiting"],
                            "failed",
                            None,
                            None,
                            Some(&why),
                            None,
                        );
                    }
                }
            }
            let _ = skip_rest(self.store, self.run_id, "skipped", &why, true);
            let _ = self
                .store
                .finish_test_run(self.run_id, "errored", Some(&why));
        }
    }
}

fn run(store: &Store, job: &Job) -> IpcResult<()> {
    let Some(row) = store.test_run(&job.run_id)? else {
        return Ok(());
    };
    let errored = |why: &str| -> IpcResult<()> {
        // A run that cannot start still starts, so its end is recorded the same way.
        if store.start_test_run(&row.id, 0, "")? {
            skip_rest(store, &row.id, "skipped", why, true)?;
            store.finish_test_run(&row.id, "errored", Some(why))?;
        }
        Ok(())
    };
    let Ok(test) = super::parse(&row.definition) else {
        return errored("The test file no longer checks out.");
    };
    let git = crate::git::Git::new(&job.env)?;
    let place = match row.workspace_id.as_deref() {
        Some(id) => Place::load(store, id, &git)?,
        None => None,
    };
    let Some(place) = place else {
        return errored("The workspace is gone.");
    };
    let worktree = PathBuf::from(&place.workspace.path);
    if !worktree.is_dir() {
        return errored("The workspace's folder is gone.");
    }
    let output_dir = runs_dir(&job.data_dir).join(&row.id);
    let scratch = output_dir.join("scratch");
    if let Err(error) = std::fs::create_dir_all(&scratch) {
        return errored(&format!("Cannot make {}: {error}", output_dir.display()));
    }
    let port = match free_port() {
        Ok(port) => port,
        Err(error) => return errored(&format!("Cannot find a free port: {error}")),
    };
    if !store.start_test_run(&row.id, port, &output_dir.to_string_lossy())? {
        return Ok(()); // Cancelled between the tick and now.
    }
    // From here the run is running, and whatever happens it must stop being so.
    let mut left = Leftovers {
        store,
        run_id: &row.id,
        servers: Mutex::new(Vec::new()),
        scratch: scratch.clone(),
        unfinished: None,
    };
    let deadline = Instant::now() + Duration::from_secs(u64::from(test.timeout_secs));
    let carried = (|| -> IpcResult<PhaseEnd> {
        let env: BTreeMap<String, String> = match &row.project_id {
            Some(project_id) => store.project_test_env(project_id)?.into_iter().collect(),
            None => BTreeMap::new(),
        };
        // The browser a `browser` step would use, found once: the project's named one, else what
        // is on the machine. None when there is none; such a step then fails saying so.
        let setting = match &row.project_id {
            Some(project_id) => store.project_test_settings(project_id)?.browser,
            None => String::new(),
        };
        let browser = crate::smoke::browser::find_browser(&setting);
        let mut vars = Vars {
            place,
            run_id: row.id.clone(),
            port,
            dir: scratch.clone(),
            inputs: serde_json::from_str(&row.inputs).unwrap_or_default(),
            env,
            steps: BTreeMap::new(),
        };
        phases(
            store,
            job,
            &row,
            &test,
            &worktree,
            &output_dir,
            browser.as_deref(),
            &mut vars,
            deadline,
            &left.servers,
        )
    })();
    let outcome = match carried {
        Ok(outcome) => outcome,
        Err(error) => {
            left.unfinished = Some(format!(
                "Yardsort could not see the run through: {}",
                error.message
            ));
            return Err(error);
        }
    };
    left.clear();

    let (status, error) = match outcome {
        PhaseEnd::Passed => ("passed", None),
        PhaseEnd::Failed => ("failed", None),
        PhaseEnd::Stopped(Stop::Cancelled) => {
            ("cancelled", store.test_run(&row.id)?.and_then(|r| r.error))
        }
        PhaseEnd::Stopped(Stop::RunTimedOut) => (
            "failed",
            Some(format!(
                "Timed out after {}.",
                exec::duration_words(u64::from(test.timeout_secs))
            )),
        ),
        PhaseEnd::Stopped(Stop::ServerExited { step_id, exit }) => (
            "failed",
            Some(format!(
                "`{step_id}` exited with {exit} before the run ended."
            )),
        ),
        PhaseEnd::Stopped(Stop::ServerOutputCapped { step_id }) => (
            "failed",
            Some(format!(
                "`{step_id}` wrote more than {} of output, so it was stopped.",
                exec::output_cap_words()
            )),
        ),
        PhaseEnd::Gone => return Ok(()),
    };
    store.finish_test_run(&row.id, status, error.as_deref())?;
    Ok(())
}

/// Setup, steps and teardown, in order: setup and steps until the first failure or stop, the
/// teardown whatever happened, as long as the run is still the runner's.
#[allow(clippy::too_many_arguments)]
fn phases(
    store: &Store,
    job: &Job,
    row: &TestRunRow,
    test: &Test,
    worktree: &Path,
    output_dir: &Path,
    browser: Option<&Path>,
    vars: &mut Vars,
    deadline: Instant,
    servers: &Mutex<Vec<Server>>,
) -> IpcResult<PhaseEnd> {
    let mut outcome = phase(
        store,
        job,
        row,
        test,
        Phase::Setup,
        worktree,
        output_dir,
        browser,
        vars,
        deadline,
        servers,
    )?;
    if outcome == PhaseEnd::Passed {
        outcome = phase(
            store,
            job,
            row,
            test,
            Phase::Steps,
            worktree,
            output_dir,
            browser,
            vars,
            deadline,
            servers,
        )?;
    }
    if outcome != PhaseEnd::Gone {
        // What setup or steps did not reach is skipped, with the reason, before the teardown.
        let why = match &outcome {
            PhaseEnd::Passed | PhaseEnd::Gone => None,
            PhaseEnd::Failed => Some("An earlier step failed.".to_owned()),
            PhaseEnd::Stopped(stop) => Some(skip_reason(stop)),
        };
        if let Some(why) = why {
            let to = if outcome == PhaseEnd::Stopped(Stop::Cancelled) {
                "cancelled"
            } else {
                "skipped"
            };
            if !skip_rest(store, &row.id, to, &why, false)? {
                outcome = PhaseEnd::Gone;
            }
        }
    }
    if outcome != PhaseEnd::Gone {
        let teardown = phase(
            store,
            job,
            row,
            test,
            Phase::Teardown,
            worktree,
            output_dir,
            browser,
            vars,
            deadline,
            servers,
        )?;
        if teardown == PhaseEnd::Gone {
            outcome = PhaseEnd::Gone;
        }
    }
    Ok(outcome)
}

/// Why the steps after a stop did not run.
fn skip_reason(stop: &Stop) -> String {
    match stop {
        Stop::Cancelled => "The run was cancelled.".to_owned(),
        Stop::RunTimedOut => "The run's time limit passed.".to_owned(),
        Stop::ServerExited { step_id, exit } => {
            format!("`{step_id}` exited with {exit} before the run ended.")
        }
        Stop::ServerOutputCapped { step_id } => format!(
            "`{step_id}` wrote more than {} of output, so it was stopped.",
            exec::output_cap_words()
        ),
    }
}

/// Run one phase's steps in order. Setup and steps stop at the first failure; teardown runs
/// every step whatever happens. Steps not reached are marked skipped with the reason.
#[allow(clippy::too_many_arguments)]
fn phase(
    store: &Store,
    job: &Job,
    row: &TestRunRow,
    test: &Test,
    which: Phase,
    worktree: &Path,
    output_dir: &Path,
    browser: Option<&Path>,
    vars: &mut Vars,
    deadline: Instant,
    servers: &Mutex<Vec<Server>>,
) -> IpcResult<PhaseEnd> {
    let steps: &[Step] = match which {
        Phase::Setup => &test.setup,
        Phase::Steps => &test.steps,
        Phase::Teardown => &test.teardown,
    };
    let watching = Watching {
        store,
        run_id: &row.id,
        deadline,
        servers,
        teardown: which == Phase::Teardown,
        last_asked: Mutex::new(Instant::now() - Duration::from_secs(1)),
        cancelled: AtomicBool::new(false),
    };
    let mut end = PhaseEnd::Passed;
    for (index, step) in steps.iter().enumerate() {
        if end != PhaseEnd::Passed && which != Phase::Teardown {
            // Everything after a failure or a stop is skipped, with the reason.
            let why = match &end {
                PhaseEnd::Failed => format!("An earlier step failed (`{}`).", steps[index - 1].id),
                PhaseEnd::Stopped(stop) => skip_reason(stop),
                PhaseEnd::Passed | PhaseEnd::Gone => unreachable!(),
            };
            let to = if end == PhaseEnd::Stopped(Stop::Cancelled) {
                "cancelled"
            } else {
                "skipped"
            };
            if !mark(
                store,
                &row.id,
                &step.id,
                &["pending"],
                to,
                None,
                None,
                Some(&why),
                None,
            )? {
                return Ok(PhaseEnd::Gone);
            }
            continue;
        }
        if let Some(stop) = watching.stop() {
            // Between steps: the stop is seen before the next one starts.
            note_server_stop(store, &row.id, &stop, servers)?;
            let to = if stop == Stop::Cancelled {
                "cancelled"
            } else {
                "skipped"
            };
            let why = skip_reason(&stop);
            end = PhaseEnd::Stopped(stop);
            if !mark(
                store,
                &row.id,
                &step.id,
                &["pending"],
                to,
                None,
                None,
                Some(&why),
                None,
            )? {
                return Ok(PhaseEnd::Gone);
            }
            continue;
        }
        if let Action::Manual { prompt } = &step.action {
            let rendered = vars.render(prompt);
            let outputs = serde_json::json!({ "prompt": rendered }).to_string();
            if !mark(
                store,
                &row.id,
                &step.id,
                &["pending"],
                "waiting",
                None,
                Some(&outputs),
                None,
                None,
            )? {
                return Ok(PhaseEnd::Gone);
            }
            match wait_for_answer(store, &row.id, &step.id, &watching)? {
                Answer::Given { passed, outputs } => {
                    vars.steps.insert(step.id.clone(), outputs);
                    if !passed && which != Phase::Teardown {
                        end = PhaseEnd::Failed;
                    }
                }
                Answer::Stopped(stop) => {
                    note_server_stop(store, &row.id, &stop, servers)?;
                    end = PhaseEnd::Stopped(stop);
                }
                Answer::Gone => return Ok(PhaseEnd::Gone),
            }
            continue;
        }
        if !mark(
            store,
            &row.id,
            &step.id,
            &["pending"],
            "running",
            None,
            None,
            None,
            None,
        )? {
            return Ok(PhaseEnd::Gone);
        }
        let ctx = Context {
            env: &job.env,
            worktree,
            output_dir,
            vars,
            browser,
        };
        let mut started = Vec::new();
        let done: StepEnd = exec::carry_out(&ctx, &watching, &step.id, &step.action, &mut started);
        for started in started {
            servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Server {
                    started,
                    ended: None,
                });
        }
        let outputs = serde_json::to_string(&done.outputs).unwrap_or_else(|_| "{}".to_owned());
        let screenshots = (!done.screenshots.is_empty())
            .then(|| serde_json::to_string(&done.screenshots).unwrap_or_else(|_| "[]".to_owned()));
        if !mark(
            store,
            &row.id,
            &step.id,
            &["running"],
            done.status,
            done.exit,
            Some(&outputs),
            done.note.as_deref(),
            screenshots.as_deref(),
        )? {
            return Ok(PhaseEnd::Gone);
        }
        vars.steps.insert(step.id.clone(), done.outputs);
        if let Some(stop) = &done.stopped {
            note_server_stop(store, &row.id, stop, servers)?;
        }
        if which == Phase::Teardown {
            continue;
        }
        match done.stopped {
            Some(stop) => end = PhaseEnd::Stopped(stop),
            None if done.status != "passed" => end = PhaseEnd::Failed,
            None => {}
        }
    }
    Ok(end)
}

/// A `start` step whose process ended before the run did, or wrote past the cap and was
/// stopped, is marked failed, with the last lines it wrote. Other stops are not a server's.
fn note_server_stop(
    store: &Store,
    run_id: &str,
    stop: &Stop,
    servers: &Mutex<Vec<Server>>,
) -> IpcResult<()> {
    let (step_id, mut note) = match stop {
        Stop::ServerExited { step_id, exit } => {
            (step_id, format!("Exited with {exit} before the run ended."))
        }
        Stop::ServerOutputCapped { step_id } => (
            step_id,
            format!(
                "Wrote more than {} of output, so it was stopped.",
                exec::output_cap_words()
            ),
        ),
        Stop::Cancelled | Stop::RunTimedOut => return Ok(()),
    };
    // What a server wrote past the cap is not worth quoting; what one wrote before dying is.
    let tail = if matches!(stop, Stop::ServerOutputCapped { .. }) {
        String::new()
    } else {
        let servers = servers.lock().unwrap_or_else(PoisonError::into_inner);
        servers
            .iter()
            .find(|s| s.started.step_id == *step_id)
            .map(|s| {
                let stderr = exec::read_capped(&s.started.stderr, exec::MAX_VARIABLE_BYTES);
                let text = if stderr.trim().is_empty() {
                    exec::read_capped(&s.started.stdout, exec::MAX_VARIABLE_BYTES)
                } else {
                    stderr
                };
                exec::last_lines(&text, 8)
            })
            .unwrap_or_default()
    };
    if !tail.is_empty() {
        note.push_str("\nlast lines:\n");
        note.push_str(&exec::indent(&tail, "  "));
    }
    mark(
        store,
        run_id,
        step_id,
        &["passed"],
        "failed",
        None,
        None,
        Some(&note),
        None,
    )?;
    Ok(())
}

/// How a `manual` step's wait ended.
enum Answer {
    /// A person answered, and the step left its note.
    Given {
        passed: bool,
        outputs: BTreeMap<String, String>,
    },
    /// The run stopped while it waited: a cancel is still a cancel, not a failed answer.
    Stopped(Stop),
    /// The run ended from outside.
    Gone,
}

/// Wait for a `manual` step to be answered in the app. A cancel, the run's limit or a server
/// going ends the wait with that reason.
fn wait_for_answer(
    store: &Store,
    run_id: &str,
    step_id: &str,
    watching: &Watching<'_>,
) -> IpcResult<Answer> {
    loop {
        let Some(step) = store.test_step(run_id, step_id)? else {
            return Ok(Answer::Gone);
        };
        match step.status.as_str() {
            "passed" => {
                return Ok(Answer::Given {
                    passed: true,
                    outputs: step.outputs(),
                })
            }
            "failed" => {
                return Ok(Answer::Given {
                    passed: false,
                    outputs: step.outputs(),
                })
            }
            "waiting" => {}
            _ => return Ok(Answer::Gone),
        }
        if let Some(stop) = watching.stop() {
            let (to, note) = match &stop {
                Stop::Cancelled => (
                    "cancelled",
                    "The run was cancelled while this waited.".to_owned(),
                ),
                Stop::RunTimedOut => (
                    "failed",
                    "The run's time limit passed while this waited.".to_owned(),
                ),
                Stop::ServerExited { step_id, exit } => (
                    "failed",
                    format!("`{step_id}` exited with {exit} while this waited."),
                ),
                Stop::ServerOutputCapped { step_id } => (
                    "failed",
                    format!(
                        "`{step_id}` wrote more than {} of output while this waited, so it was stopped.",
                        exec::output_cap_words()
                    ),
                ),
            };
            if !mark(
                store,
                run_id,
                step_id,
                &["waiting"],
                to,
                None,
                None,
                Some(&note),
                None,
            )? {
                return Ok(Answer::Gone);
            }
            return Ok(Answer::Stopped(stop));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Every step still pending — the teardown's too, when `teardown` — becomes `to`, with the
/// reason. False when the run ended from outside meanwhile.
fn skip_rest(store: &Store, run_id: &str, to: &str, why: &str, teardown: bool) -> IpcResult<bool> {
    for step in store.test_steps(run_id)? {
        if step.status != "pending" || (!teardown && step.phase == "teardown") {
            continue;
        }
        if !mark(
            store,
            run_id,
            &step.step_id,
            &["pending"],
            to,
            None,
            None,
            Some(why),
            None,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn mark(
    store: &Store,
    run_id: &str,
    step_id: &str,
    from: &[&str],
    to: &str,
    exit: Option<i64>,
    outputs: Option<&str>,
    note: Option<&str>,
    screenshots: Option<&str>,
) -> IpcResult<bool> {
    Ok(store.move_test_step(
        run_id,
        step_id,
        from,
        &StepChange {
            to,
            exit,
            outputs,
            note,
            screenshots,
        },
    )?)
}

/// A port nobody is listening on right now: bound and let go. What is started on it must be
/// quick about it, as anything on this machine may take it meanwhile.
pub fn free_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests;
