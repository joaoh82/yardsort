#!/usr/bin/env bash
# Retake the screenshots in docs/images/ without leaking anything of your own into them.
#
#   scripts/screenshots.sh setup     # throwaway profile, agent shims, demo projects
#   scripts/screenshots.sh seed      # add the demo projects to the running app's profile
#   scripts/screenshots.sh usage     # write the Usage view's demo logs again, ending today
#   scripts/screenshots.sh shoot composer
#   scripts/screenshots.sh size      # measure the window without writing anything
#   scripts/screenshots.sh clean     # remove everything setup made
#
# A throwaway profile (YARDSORT_DATA_DIR, YARDSORT_WORKTREE_ROOT) keeps your projects and
# sessions out of the shots, but three things it does not isolate, and all have leaked before:
#
#   Agent paths. Settings -> Harnesses prints "Found at …", a real path under your home. So
#   `setup` puts shims on PATH and hands the app a stand-in login shell that finds them first —
#   the environment probe runs `$SHELL -i -l -c` (crates/core/src/env.rs), and your own rc files
#   would put the real paths back in front.
#
#   The TypeSafe key. It lives in the OS credential store, which is per user, not per profile,
#   so Settings -> Assist shows the configured state and the key's last characters. Never press
#   Forget to clear it; the launch line below makes the store unreachable for that one process
#   instead. XDG_RUNTIME_DIR is left alone — the Wayland socket is under it.
#
#   What is behind the window. Omarchy's Hyprland gives every window a little transparency, and
#   through it the terminal behind — with your own work in it — shows faintly in every dark area.
#   `shoot` makes the window opaque first; where it cannot, put nothing behind the window.
#
#   The demo repositories point at remotes that do not exist, so `setup` also puts a stand-in
#   `gh` on that PATH. It answers what the Pull requests view, the workflow-run shot and the
#   pull-request badges ask — the list, one pull request in full, the open ones, the comments
#   on lines — what the Tasks view asks — the open and closed issues, one in full, the
#   labels and who can be assigned — a trigger's watch of one pull request, from
#   `watch-<number>.json` when there is one — and what the clone dialog asks of the account — your
#   repositories, a search, the clone protocol — from files `setup` writes under the demo
#   folder, and refuses everything else, every write among it.
#   The pull request the Code tab shows has real commits on a real branch, and the refs the
#   diff is read from are already there, so nothing is fetched.
#
# `seed` writes the three demo projects, a workspace on the pull request's branch that was
# started from one of the demo tasks, a handful of smoke test runs, and six schedules and five
# triggers with their history into the profile's database once the app has created it, so nothing has to be typed
# into the window.
#
# `shoot` finds the window by the profile behind it, so an ordinary copy of
# Yardsort left open cannot be captured by mistake. It needs Hyprland, grim and jq; on anything
# else, size the window to the logical equivalent of 1875x1175 and capture it by hand. `setup`
# needs python3, and `seed` needs sqlite3 and python3.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$(pwd)

SHOT=/tmp/ys-shot        # the throwaway profile: data dir and the stand-in login shell
AGENTS=/tmp/agents       # shims, so Settings prints "Found at /tmp/agents/claude"
DEMO=/tmp/yardsort-demo  # the projects the screenshots show

# What the images in docs/images/ measure. Keeping every shot the same size is what makes them
# look like one set, and the website lays them out assuming it.
WIDTH=1875
HEIGHT=1175

# Commands the agents need on a PATH that holds nothing else. node and npm are here because the
# demo project's tests are `node --test`, and an agent has nothing but this PATH to run them.
SHIMMED=(claude codex grok opencode omp cursor-agent pi node npm npx git)

# Hyprland 0.56 moved dispatchers to a Lua API and the old argv form stopped parsing, so each
# call is made the new way and falls back to the old one. Omarchy's own scripts do the same.
dispatch() {
  local lua=$1
  shift
  hyprctl dispatch "$lua" >/dev/null 2>&1 && return 0
  hyprctl dispatch "$@" >/dev/null 2>&1 && return 0
  # Without this the script dies on `set -e` with nothing but hyprctl's exit code.
  echo "hyprctl rejected both forms of this dispatch: $lua" >&2
  return 1
}

usage() {
  sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
  exit "${1:-0}"
}

# --------------------------------------------------------------------------------------------

setup() {
  rm -rf "$SHOT" "$AGENTS" "$DEMO"
  mkdir -p "$SHOT/data" "$AGENTS" "$DEMO/repos" "$DEMO/wt"
  # Usage reads agent logs independently of the profile. Never let it read real conversations.
  mkdir -p "$SHOT/claude" "$SHOT/codex" "$SHOT/grok"

  for command in "${SHIMMED[@]}"; do
    local real
    real=$(command -v "$command" 2>/dev/null || true)
    if [ -z "$real" ]; then
      echo "  ! $command is not installed"
      continue
    fi
    real=$(readlink -f "$real")
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$real" >"$AGENTS/$command"
    chmod +x "$AGENTS/$command"
    echo "  shim $AGENTS/$command"
  done

  # The demo repositories' remotes do not exist, so the real `gh` would only ever say so. This
  # one answers from the files `demo_pull_requests` writes for the repository it is run in,
  # which it tells by the remote's name. `pr list --head` is what the workflow-run shot and the
  # badges ask; the rest is the Pull requests view.
  cat >"$AGENTS/gh" <<EOF
#!/bin/sh
DEMO=$DEMO
EOF
  cat >>"$AGENTS/gh" <<'EOF'
# The clone dialog asks about the account, from no repository at all: the list of your
# repositories, a search, and which protocol to clone with.
case "$*" in
  "config get git_protocol") echo https; exit 0 ;;
  *"viewer{login repositories"*) cat "$DEMO/gh/repositories.json"; exit 0 ;;
  "api -X GET search/repositories"*) cat "$DEMO/gh/search.json"; exit 0 ;;
esac
repo=$(git remote get-url origin 2>/dev/null | sed 's|.*/||; s|\.git$||')
dir="$DEMO/gh/$repo"
[ -n "$repo" ] && [ -d "$dir" ] || { echo "gh: this is the screenshot stand-in; no demo data for '$repo'" >&2; exit 1; }
# The number after `pr view` or in `pulls/<n>/comments`; empty when there is none.
number=$(printf '%s\n' "$@" | sed -n 's|^repos/.*/pulls/\([0-9]*\)/comments$|\1|p; /^[0-9][0-9]*$/p' | head -1)
case "$1 $2" in
  "pr list")
    branch=
    while [ $# -gt 0 ]; do
      case $1 in --head) branch=$2; shift ;; esac
      shift
    done
    if [ -n "$branch" ]; then
      jq --arg b "$branch" '[.[] | select(.headRefName == $b and .state == "OPEN")]' "$dir/list.json"
    else
      cat "$dir/list.json"
    fi
    ;;
  "pr view") cat "$dir/view-$number.json" ;;
  "api graphql")
    # One endpoint, several questions: told apart by what the query asks for.
    case "$*" in
      *"issue(number:"*) cat "$dir/issue-$(printf '%s\n' "$@" | sed -n 's|^number=\([0-9]*\)$|\1|p').json" ;;
      *"issues(states:CLOSED"*) cat "$dir/issues-closed.json" ;;
      *"issues(states:OPEN"*) cat "$dir/issues-open.json" ;;
      *assignableUsers*) cat "$dir/assignees.json" ;;
      # A trigger's watch of one pull request.
      *"pullRequest(number:"*) cat "$dir/watch-$(printf '%s\n' "$@" | sed -n 's|^number=\([0-9]*\)$|\1|p').json" ;;
      *) cat "$dir/open.json" ;;
    esac
    ;;
  "label list") cat "$dir/labels.json" ;;
  "api --paginate")
    if [ -f "$dir/comments-$number.json" ]; then cat "$dir/comments-$number.json"; else echo '[[]]'; fi
    ;;
  *) echo "gh: this is the screenshot stand-in; '$1 $2' is not answered" >&2; exit 1 ;;
esac
EOF
  chmod +x "$AGENTS/gh"
  echo "  stand-in $AGENTS/gh (answers from $DEMO/gh)"

  cat >"$SHOT/loginshell" <<'EOF'
#!/bin/sh
# Stands in for the login shell Yardsort probes, so the shims come first and no path under
# $HOME can reach a screenshot. Four entries, which is what the status bar will read.
PATH=/tmp/agents:/usr/local/bin:/usr/bin:/bin
export PATH
while [ $# -gt 0 ]; do
  case $1 in
    -c) shift; exec /bin/sh -c "$1" ;;
    *) shift ;;
  esac
done
exec /bin/sh
EOF
  chmod +x "$SHOT/loginshell"

  demo_projects
  demo_pull_requests
  demo_tasks
  demo_repositories
  demo_usage
  echo
  echo "Start the app with the throwaway profile, then run 'scripts/screenshots.sh seed' to add"
  echo "the demo projects to it (or add them by hand, in this order: weather-cli, api-gateway,"
  echo "docs-site, all under $DEMO/repos):"
  echo
  cat <<EOF
  YARDSORT_DATA_DIR=$SHOT/data \\
  YARDSORT_WORKTREE_ROOT=$DEMO/wt \\
  YARDSORT_YS_DIR=$DEMO/bin \\
  CLAUDE_CONFIG_DIR=$SHOT/claude \\
  CODEX_HOME=$SHOT/codex \\
  GROK_HOME=$SHOT/grok \\
  SHELL=$SHOT/loginshell \\
  DBUS_SESSION_BUS_ADDRESS=unix:path=$SHOT/no-bus \\
  just dev
EOF
}

# A git repository with no trace of whoever runs this: a commit list must not carry your name.
demo_repo() {
  local dir="$DEMO/repos/$1"
  mkdir -p "$dir"
  git -C "$dir" init -q -b main
  git -C "$dir" config user.name "Demo"
  git -C "$dir" config user.email "demo@example.com"
  cd "$dir"
}

commit_all() {
  git add -A
  git -c commit.gpgsign=false commit -qm "$1"
}

# The projects the shots show. weather-cli is a real, metric-only CLI with tests, so the task
# the screenshots put an agent to work on — adding imperial units — is one it can actually do.
demo_projects() {
  demo_repo weather-cli
  mkdir -p src tests
  cat >package.json <<'EOF'
{
  "name": "weather-cli",
  "version": "1.2.0",
  "description": "Today's weather for a city, in one line",
  "type": "module",
  "bin": { "weather": "src/cli.js" },
  "scripts": { "test": "node --test" }
}
EOF
  cat >README.md <<'EOF'
# weather-cli

Today's weather for a city, in one line.

```sh
weather Lisbon
# Lisbon: 21°C, wind 12 km/h
```

## Install

```sh
npm install -g weather-cli
```

## How it works

Forecasts come from [Open-Meteo](https://open-meteo.com), which needs no API key. The city is
geocoded first, then the current conditions are read from the forecast endpoint.
EOF
  cat >src/forecast.js <<'EOF'
const GEOCODE = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST = "https://api.open-meteo.com/v1/forecast";

/** The first city Open-Meteo matches for `name`, or null. */
export async function findCity(name) {
  const response = await fetch(`${GEOCODE}?name=${encodeURIComponent(name)}&count=1`);
  if (!response.ok) throw new Error(`Geocoding failed: ${response.status}`);
  const { results } = await response.json();
  return results?.[0] ?? null;
}

/** Current conditions for a city, always in metric: the API is asked for nothing else. */
export async function fetchForecast(city) {
  const query = `latitude=${city.latitude}&longitude=${city.longitude}&current_weather=true`;
  const response = await fetch(`${FORECAST}?${query}`);
  if (!response.ok) throw new Error(`Forecast failed: ${response.status}`);
  const { current_weather: current } = await response.json();
  return { city: city.name, temperature: current.temperature, wind: current.windspeed };
}
EOF
  cat >src/render.js <<'EOF'
/** One line: the city, its temperature and its wind speed. */
export function render(forecast) {
  const temperature = Math.round(forecast.temperature);
  const wind = Math.round(forecast.wind);
  return `${forecast.city}: ${temperature}°C, wind ${wind} km/h`;
}
EOF
  cat >src/cli.js <<'EOF'
#!/usr/bin/env node
import { fetchForecast, findCity } from "./forecast.js";
import { render } from "./render.js";

const name = process.argv.slice(2).join(" ").trim();
if (!name) {
  console.error("usage: weather <city>");
  process.exit(1);
}

const city = await findCity(name);
if (!city) {
  console.error(`No such city: ${name}`);
  process.exit(1);
}
console.log(render(await fetchForecast(city)));
EOF
  cat >tests/render.test.js <<'EOF'
import assert from "node:assert/strict";
import { test } from "node:test";
import { render } from "../src/render.js";

const lisbon = { city: "Lisbon", temperature: 21.4, wind: 11.6 };

test("renders a forecast in one line", () => {
  assert.equal(render(lisbon), "Lisbon: 21°C, wind 12 km/h");
});

test("rounds to whole units", () => {
  assert.equal(render({ ...lisbon, temperature: 20.5 }), "Lisbon: 21°C, wind 12 km/h");
});
EOF
  # Smoke tests travel with the branch, in `.yardsort/tests`. These two need nothing but a
  # shell — no server, no browser — so a shot of the Tests view can be taken with no network.
  mkdir -p .yardsort/tests
  cat >.yardsort/tests/version-check.yaml <<'EOF'
id: version-check
name: Node is new enough to run
description: Checks the Node runtime the CLI needs is on the machine and reports a modern version.
version: 1

steps:
  - id: node
    action: run
    program: node
    args: [--version]
    expect:
      exit: 0
      stdout_matches: '^v\d+\.'
EOF
  cat >.yardsort/tests/unit-tests.yaml <<'EOF'
id: unit-tests
name: The test suite passes
description: Runs the project's own unit tests with node --test and checks they all pass.
version: 1

steps:
  - id: tests
    action: run
    program: node
    args: [--test]
    expect:
      exit: 0
      stdout_contains: pass
EOF
  commit_all "Read the wind speed from the current conditions"

  demo_repo api-gateway
  printf '# api-gateway\n\nRoutes public traffic to the internal services.\n' >README.md
  mkdir -p .yardsort/tests
  cat >.yardsort/tests/readme.yaml <<'EOF'
id: readme
name: The service README is present
description: A shell-only sanity check that the repository README is there and names the service.
version: 1

steps:
  - id: readme
    action: run
    program: cat
    args: [README.md]
    expect:
      exit: 0
      stdout_contains: api-gateway
EOF
  commit_all "Initial commit"

  demo_repo docs-site
  printf '# docs-site\n\nThe documentation site.\n' >README.md
  commit_all "Initial commit"
}

# The pull requests the Pull requests view shows: a handful across the three projects, in every
# state the view can show, and one with real commits on a real branch so that its Code tab reads
# a diff. The remotes are named but do not exist; the stand-in `gh` answers for them, and the
# refs the diff is read from are set here so git has nothing to fetch.
demo_pull_requests() {
  local name
  for name in weather-cli api-gateway docs-site; do
    git -C "$DEMO/repos/$name" remote add origin "https://github.com/yardsort-demo/$name.git"
  done

  # Pull request #12's branch: a converter and its tests, as the agent in the shots would write
  # it. The commit is made in a worktree on the branch, never in the main checkout: which
  # workspace a pull request belongs to is read from git's own history of what was checked out
  # and committed where, and `seed` adds a workspace on this worktree so the row links to it.
  mkdir -p "$DEMO/wt/weather-cli"
  git -C "$DEMO/repos/weather-cli" worktree add -q -b ys/celsius-fahrenheit \
    "$DEMO/wt/weather-cli/celsius-fahrenheit" main
  cd "$DEMO/wt/weather-cli/celsius-fahrenheit"
  git config user.name "Demo"
  git config user.email "demo@example.com"
  cat >src/units.js <<'EOF'
/** The unit systems the CLI can print in. Metric is what the API answers in. */
export const UNITS = ["metric", "imperial"];

/** Degrees Fahrenheit for a Celsius reading, unrounded: rendering rounds last. */
export function toFahrenheit(celsius) {
  return (celsius * 9) / 5 + 32;
}

/** Miles per hour for a wind speed in km/h. */
export function toMilesPerHour(kmh) {
  return kmh / 1.609344;
}

/** A forecast in `units`, converting from the metric one the API gave. */
export function convert(forecast, units) {
  if (units === "metric") return forecast;
  return {
    ...forecast,
    temperature: toFahrenheit(forecast.temperature),
    wind: toMilesPerHour(forecast.wind),
  };
}
EOF
  cat >tests/units.test.js <<'EOF'
import assert from "node:assert/strict";
import { test } from "node:test";
import { convert, toFahrenheit, toMilesPerHour } from "../src/units.js";

test("converts freezing and boiling points", () => {
  assert.equal(toFahrenheit(0), 32);
  assert.equal(toFahrenheit(100), 212);
});

test("converts wind speed to miles per hour", () => {
  assert.equal(Math.round(toMilesPerHour(16.09344)), 10);
});

test("leaves a metric forecast alone", () => {
  const lisbon = { city: "Lisbon", temperature: 21.4, wind: 11.6 };
  assert.equal(convert(lisbon, "metric"), lisbon);
});
EOF
  cat >src/render.js <<'EOF'
/** One line: the city, its temperature and its wind speed, in the units asked for. */
export function render(forecast, units = "metric") {
  const temperature = Math.round(forecast.temperature);
  const wind = Math.round(forecast.wind);
  if (units === "imperial") return `${forecast.city}: ${temperature}°F, wind ${wind} mph`;
  return `${forecast.city}: ${temperature}°C, wind ${wind} km/h`;
}
EOF
  commit_all "Add a Celsius/Fahrenheit converter and imperial output"
  local head base
  head=$(git rev-parse HEAD)
  base=$(git rev-parse main)
  git update-ref refs/yardsort/pull/12/head "$head"
  git update-ref refs/yardsort/pull/12/base "$base"
  cd "$repo"

  # What `gh` answers, per repository, in the shapes gh 2.102.0 prints (see
  # crates/core/fixtures/gh/2.102.0). Times are relative to now so the view's "3 h ago" reads
  # right whenever the shots are taken. Names are historical, not anyone's account.
  mkdir -p "$DEMO/gh"
  HEAD_OID=$head BASE_OID=$base DEMO="$DEMO" python3 - <<'EOF'
import json, os
from datetime import datetime, timedelta, timezone

demo = os.environ["DEMO"]
head, base = os.environ["HEAD_OID"], os.environ["BASE_OID"]
now = datetime.now(timezone.utc)
ago = lambda hours: (now - timedelta(hours=hours)).strftime("%Y-%m-%dT%H:%M:%SZ")
oid = lambda n: ("%02x" % n) * 20
user = lambda login: {"id": f"U_{login}", "is_bot": False, "login": login, "name": login.title()}

def check(name, workflow, state, number, done=True):
    conclusion = {"ok": "SUCCESS", "fail": "FAILURE", "run": None, "skip": "SKIPPED"}[state]
    return {
        "__typename": "CheckRun",
        "name": name,
        "workflowName": workflow,
        "status": "COMPLETED" if conclusion else "IN_PROGRESS",
        "conclusion": conclusion,
        "startedAt": ago(2),
        "completedAt": ago(1) if conclusion else None,
        "detailsUrl": f"https://github.com/yardsort-demo/{workflow.lower()}/actions/runs/{number}/job/1",
    }

def review(login, state, body="", hours=1):
    return {
        "id": f"PRR_{login}_{state}",
        "author": {"login": login},
        "authorAssociation": "MEMBER",
        "body": body,
        "submittedAt": ago(hours),
        "includesCreatedEdit": False,
        "reactionGroups": [],
        "state": state,
        "commit": {"oid": ""},
    }

def comment(login, body, number, hours):
    return {
        "id": f"IC_{number}_{login}",
        "author": {"login": login},
        "authorAssociation": "MEMBER",
        "body": body,
        "createdAt": ago(hours),
        "includesCreatedEdit": False,
        "isMinimized": False,
        "minimizedReason": "",
        "reactionGroups": [],
        "url": f"https://github.com/yardsort-demo/x/pull/{number}#issuecomment-{number}",
        "viewerDidAuthor": login == "ada",
    }

def pr(repo, number, title, branch, author, state, hours, *, draft=False, checks=(),
       decision="", requests=(), reviews=(), adds=0, dels=0, mergeable="MERGEABLE",
       head_oid=None, base_oid=None, body="", comments=(), full_reviews=(), files=1,
       updated=None):
    return {
        "number": number,
        "url": f"https://github.com/yardsort-demo/{repo}/pull/{number}",
        "title": title,
        "headRefName": branch,
        "baseRefName": "main",
        "state": state,
        "isDraft": draft,
        "author": user(author),
        "createdAt": ago(hours),
        "updatedAt": ago(updated if updated is not None else max(hours - 1, 0.5)),
        "headRefOid": head_oid or oid(number),
        "baseRefOid": base_oid or oid(200 + number),
        "additions": adds,
        "deletions": dels,
        "reviewDecision": decision,
        "reviewRequests": [{"__typename": "User", "login": login} for login in requests],
        "latestReviews": [review(*r) for r in reviews],
        "isCrossRepository": False,
        "mergeable": mergeable,
        "statusCheckRollup": [check(*c, number) for c in checks],
        "body": body,
        "comments": [comment(*c, number) for c in comments],
        "reviews": [review(*r) for r in full_reviews] or [review(*r) for r in reviews],
        "changedFiles": files,
    }

repos = {
    "weather-cli": [
        pr("weather-cli", 12, "Add a Celsius/Fahrenheit converter and imperial output",
           "ys/celsius-fahrenheit", "ada", "OPEN", 5, updated=0.7,
           checks=[("test", "CI", "ok"), ("lint", "CI", "ok"), ("package (macOS)", "CI", "run")],
           decision="REVIEW_REQUIRED", requests=["hedy"], reviews=[("grace", "COMMENTED")],
           adds=48, dels=3, head_oid=head, base_oid=base, files=3,
           body="## What\n\n`weather Lisbon --units imperial` prints °F and mph. The API is still "
                "asked for metric; the conversion happens before rendering, and rendering rounds "
                "last, as it did.\n\n## How to try\n\n```sh\nweather Lisbon\n"
                "weather Lisbon --units imperial\n```\n\n- [x] converter with tests\n"
                "- [x] `render` takes the unit system\n- [ ] README",
           comments=[("grace", "Tried it: `weather Lisbon --units imperial` gives "
                      "`Lisbon: 70°F, wind 7 mph`. One question on the rounding, on the line.", 1.5)],
           full_reviews=[("grace", "COMMENTED", "", 1.4)]),
        pr("weather-cli", 11, "Cache geocoding results for an hour", "ys/geocode-cache", "hedy",
           "OPEN", 26, draft=True, checks=[("test", "CI", "run")], adds=61, dels=4,
           body="Keeps the last lookups in `~/.cache/weather-cli`. Still deciding on the file format."),
        pr("weather-cli", 9, "Round wind speed to whole km/h", "ys/round-wind", "ada", "MERGED", 70,
           checks=[("test", "CI", "ok"), ("lint", "CI", "ok")], decision="APPROVED",
           reviews=[("grace", "APPROVED")], adds=6, dels=2,
           body="`11.6 km/h` read as false precision for a forecast."),
        pr("weather-cli", 8, "Try the bulk forecast endpoint", "ys/bulk-endpoint", "radia", "CLOSED",
           150, checks=[("test", "CI", "fail")], adds=120, dels=40,
           body="Closed: it is not faster for one city, which is all the CLI asks for."),
    ],
    "api-gateway": [
        pr("api-gateway", 41, "Rate limit per API key", "ys/rate-limit", "edsger", "OPEN", 50,
           checks=[("test", "CI", "fail"), ("lint", "CI", "ok")], decision="CHANGES_REQUESTED",
           reviews=[("ada", "CHANGES_REQUESTED")], adds=210, dels=18,
           body="A token bucket per key, 600 requests a minute, in Redis."),
        pr("api-gateway", 40, "Retry upstream timeouts once", "ys/retry-timeouts", "ada", "OPEN", 7,
           checks=[("test", "CI", "ok"), ("lint", "CI", "ok")], decision="APPROVED",
           reviews=[("grace", "APPROVED")], adds=34, dels=9,
           body="One retry, only for idempotent methods, with a 200 ms backoff."),
        pr("api-gateway", 38, "Pin the base image to a digest", "ys/pin-image", "grace", "MERGED",
           100, checks=[("test", "CI", "ok")], decision="APPROVED", reviews=[("ada", "APPROVED")],
           adds=1, dels=1, body="So a rebuild is the same build."),
    ],
    "docs-site": [
        pr("docs-site", 7, "Write the install page for Windows", "ys/windows-install", "radia",
           "OPEN", 3, draft=True, adds=88, dels=0,
           body="Draft. Screenshots still to take."),
        pr("docs-site", 6, "Fix the broken links on the FAQ", "ys/faq-links", "ada", "MERGED", 45,
           checks=[("build", "Site", "ok")], decision="APPROVED", reviews=[("hedy", "APPROVED")],
           adds=4, dels=4, body="Three anchors moved with the last restructure."),
    ],
}

counts = ["ACTION_REQUIRED", "CANCELLED", "COMPLETED", "FAILURE", "IN_PROGRESS", "NEUTRAL",
          "PENDING", "QUEUED", "SKIPPED", "STALE", "STARTUP_FAILURE", "SUCCESS", "TIMED_OUT",
          "WAITING"]

def open_node(p):
    tally = {state: 0 for state in counts}
    for c in p["statusCheckRollup"]:
        tally[c["conclusion"] or "IN_PROGRESS"] += 1
    node = {k: p[k] for k in ("number", "url", "title", "isDraft", "state", "createdAt",
                              "updatedAt", "headRefName", "headRefOid", "baseRefName",
                              "isCrossRepository", "additions", "deletions", "mergeable",
                              "reviewDecision")}
    node["author"] = {"login": p["author"]["login"]}
    node["reviewRequests"] = {"nodes": [{"requestedReviewer": {"__typename": "User", "login": r["login"]}}
                                        for r in p["reviewRequests"]]}
    node["latestReviews"] = {"nodes": [{"state": r["state"], "author": r["author"]}
                                       for r in p["latestReviews"]]}
    rollup = None
    if p["statusCheckRollup"]:
        rollup = {"contexts": {
            "checkRunCountsByState": [{"state": s, "count": tally[s]} for s in counts],
            "statusContextCountsByState": [],
        }}
    node["commits"] = {"nodes": [{"commit": {"statusCheckRollup": rollup}}]}
    return node

def watch_node(p):
    """What a trigger's watch of the pull request is answered (crates/core/src/forge/watch.rs)."""
    tally = {state: 0 for state in counts}
    for c in p["statusCheckRollup"]:
        tally[c["conclusion"] or "IN_PROGRESS"] += 1
    reviews = [{
        "databaseId": 5000 + index,
        "state": r["state"],
        "submittedAt": r["submittedAt"],
        "body": r["body"],
        "url": f"{p['url']}#pullrequestreview-{5000 + index}",
        "author": {"__typename": "User", "login": r["author"]["login"]},
        "comments": {"totalCount": 0, "nodes": []},
    } for index, r in enumerate(p["reviews"])]
    comments = [{
        "databaseId": 6000 + index,
        "createdAt": c["createdAt"],
        "url": c["url"],
        "author": {"__typename": "User", "login": c["author"]["login"]},
    } for index, c in enumerate(p["comments"])]
    return {"data": {
        "viewer": {"login": "ada"},
        "repository": {"pullRequest": {
            **{k: p[k] for k in ("number", "url", "title", "state", "isDraft", "headRefName",
                                 "headRefOid", "mergeable")},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {
                "checkRunCountsByState": [{"state": s, "count": tally[s]} for s in counts],
                "statusContextCountsByState": [],
                "nodes": [{k: c[k] for k in ("__typename", "name", "status", "conclusion")}
                          for c in p["statusCheckRollup"]],
            }}}}]},
            "reviews": {"nodes": reviews},
            "comments": {"nodes": comments},
        }},
    }}

line_comments = {
    ("weather-cli", 12): [
        {"id": 1201, "in_reply_to_id": None, "login": "grace", "path": "src/units.js",
         "line": 7, "start_line": None, "side": "RIGHT", "hours": 1.4,
         "body": "Does this want rounding before the `+ 32`? 20.5°C prints 69°F here and the "
                 "metric line rounds the reading first."},
        {"id": 1202, "in_reply_to_id": 1201, "login": "ada", "path": "src/units.js",
         "line": 7, "start_line": None, "side": "RIGHT", "hours": 0.7,
         "body": "Rounding after the conversion is the more accurate of the two, and `render` "
                 "rounds last on the metric path as well. Keeping it, but the docstring should "
                 "say so."},
        {"id": 1203, "in_reply_to_id": None, "login": "grace", "path": "src/render.js",
         "line": 5, "start_line": 2, "side": "RIGHT", "hours": 1.3,
         "body": "Two template strings that differ in two characters. Worth one with the unit "
                 "names looked up?"},
    ],
}

for repo, prs in repos.items():
    out = os.path.join(demo, "gh", repo)
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "list.json"), "w") as f:
        json.dump(prs, f, indent=1)
    for p in prs:
        with open(os.path.join(out, f"view-{p['number']}.json"), "w") as f:
            json.dump(p, f, indent=1)
        if p["state"] == "OPEN":
            with open(os.path.join(out, f"watch-{p['number']}.json"), "w") as f:
                json.dump(watch_node(p), f, indent=1)
    opened = [open_node(p) for p in prs if p["state"] == "OPEN"]
    with open(os.path.join(out, "open.json"), "w") as f:
        json.dump({"data": {
            "viewer": {"login": "ada"},
            "repository": {"pullRequests": {
                "totalCount": len(opened),
                "pageInfo": {"hasNextPage": False, "endCursor": None},
                "nodes": opened,
            }},
        }}, f, indent=1)
    for (r, number), comments in line_comments.items():
        if r != repo:
            continue
        rows = []
        for c in comments:
            row = {
                "url": f"https://api.github.com/repos/yardsort-demo/{repo}/pulls/comments/{c['id']}",
                "pull_request_review_id": 4000 + c["id"],
                "id": c["id"],
                "node_id": f"PRRC_{c['id']}",
                "diff_hunk": "",
                "path": c["path"],
                "commit_id": head,
                "original_commit_id": head,
                "user": {"login": c["login"], "id": 1},
                "body": c["body"],
                "created_at": ago(c["hours"]),
                "updated_at": ago(c["hours"]),
                "html_url": f"https://github.com/yardsort-demo/{repo}/pull/{number}#discussion_r{c['id']}",
                "pull_request_url": f"https://api.github.com/repos/yardsort-demo/{repo}/pulls/{number}",
                "_links": {},
                "reactions": {"total_count": 0},
                "start_line": c["start_line"],
                "original_start_line": c["start_line"],
                "start_side": "RIGHT" if c["start_line"] else None,
                "line": c["line"],
                "original_line": c["line"],
                "side": c["side"],
                "author_association": "MEMBER",
                "original_position": 1,
                "position": 1,
                "subject_type": "line",
            }
            if c["in_reply_to_id"]:
                row["in_reply_to_id"] = c["in_reply_to_id"]
            rows.append(row)
        with open(os.path.join(out, f"comments-{number}.json"), "w") as f:
            json.dump([rows], f, indent=1)
print("  pull requests for weather-cli, api-gateway and docs-site under", os.path.join(demo, "gh"))
EOF
}

# What the Tasks view shows: each demo repository's issues, as `gh api graphql` would answer for
# them, with invented people. Times are counted back from now, so the ages read well whenever
# the shot is taken.
demo_tasks() {
  DEMO="$DEMO" python3 - <<'EOF'
import json, os
from datetime import datetime, timedelta, timezone

demo = os.environ["DEMO"]
now = datetime.now(timezone.utc)
ago = lambda hours: (now - timedelta(hours=hours)).strftime("%Y-%m-%dT%H:%M:%SZ")

LABELS = {
    "bug": "d73a4a", "enhancement": "a2eeef", "documentation": "0075ca", "question": "d876e3",
    "good first issue": "7057ff", "windows": "1d76db", "performance": "fbca04",
}
MAINTAINERS = {"ada", "hedy"}
BOTS = {"triage-bot"}

def who(login):
    if login is None:
        return None
    return {"__typename": "Bot" if login in BOTS else "User", "login": login}

def association(login):
    return "MEMBER" if login in MAINTAINERS else "NONE"

def issue(repo, number, title, author, hours, labels=(), assignees=(), comments=(), body="",
          state="OPEN", reason=None, updated=None, closes=()):
    said = [{
        "authorAssociation": association(login),
        "author": who(login),
        "body": text,
        "createdAt": ago(at),
        "url": f"https://github.com/yardsort-demo/{repo}/issues/{number}#issuecomment-{9000 + number * 10 + i}",
        "isMinimized": False,
        "minimizedReason": None,
    } for i, (login, text, at) in enumerate(comments)]
    return {
        "number": number,
        "url": f"https://github.com/yardsort-demo/{repo}/issues/{number}",
        "title": title,
        "state": state,
        "stateReason": reason,
        "createdAt": ago(hours),
        "updatedAt": ago(updated if updated is not None else (comments[-1][2] if comments else hours)),
        "authorAssociation": association(author),
        "author": who(author),
        "labels": {"nodes": [{"name": name, "color": LABELS[name]} for name in labels]},
        "assignees": {"nodes": [{"login": login} for login in assignees]},
        "closedByPullRequestsReferences": {"nodes": [{"number": n} for n in closes]},
        "body": body,
        "comments": {"totalCount": len(said), "nodes": said},
    }

repos = {
    "weather-cli": [
        issue("weather-cli", 14, "Wind speed is wrong for cities above 60° north", "grace", 30,
              labels=["bug"], comments=[
                  ("triage-bot", "Thanks for the report. A maintainer will take a look.", 29.9),
                  ("ada", "Which city, and what did you expect to see? `weather Tromsø` gives me "
                          "`wind 14 km/h`, which matches the service.", 26),
                  ("grace", "Tromsø and Reykjavik both. The service reports **m/s** for those "
                            "stations, not km/h, so the number is right and the unit is not:\n\n"
                            "```sh\n$ weather Tromsø\nTromsø: 4°C, wind 14 km/h\n```\n\n"
                            "14 m/s is about 50 km/h, which is what it felt like.", 1.2),
              ],
              body="`weather` prints a wind speed that is far too low for northern cities.\n\n"
                   "## To reproduce\n\n```sh\nweather Tromsø\n```\n\n"
                   "## Expected\n\nA wind speed that agrees with the forecast on the "
                   "service's own site.\n\n- weather-cli 1.2.0\n- macOS 15"),
        issue("weather-cli", 9, "Print the temperature in Fahrenheit", "linus", 150,
              labels=["enhancement"], assignees=["ada"], closes=[12], comments=[
                  ("ada", "Agreed. `--units imperial`, converting before rendering.", 140),
                  ("linus", "That would do it. Miles per hour for the wind too, please.", 139),
                  ("ada", "Both are in #12.", 5),
              ],
              body="I read the weather in °F. A flag would be enough."),
        issue("weather-cli", 13, "`weather` with no city should use the last one", "ken", 52,
              labels=["enhancement", "good first issue"],
              body="Typing the city every time is most of the typing."),
        issue("weather-cli", 11, "Document the exit codes", "hedy", 200,
              labels=["documentation"], comments=[
                  ("ken", "Is 2 always \"city not found\"? I am scripting around it.", 60),
              ],
              body="Scripts need to tell \"no such city\" from \"no network\"."),
        issue("weather-cli", 8, "Crash when the city name has an apostrophe", "grace", 400,
              labels=["bug"], state="CLOSED", reason="COMPLETED", updated=300, comments=[
                  ("ada", "Fixed in 1.1.2.", 300),
              ], body="`weather \"Coeur d'Alene\"` throws."),
        issue("weather-cli", 6, "Support a second weather service", "ken", 700,
              labels=["enhancement"], state="CLOSED", reason="NOT_PLANNED", updated=650,
              body="For when the first one is down."),
    ],
    "api-gateway": [
        issue("api-gateway", 231, "Rate limiter counts retried requests twice", "linus", 20,
              labels=["bug", "performance"], comments=[
                  ("hedy", "Reproduced. The retry middleware runs before the limiter.", 9),
              ], assignees=["hedy"],
              body="A client that retries once is limited at half its quota."),
        issue("api-gateway", 228, "Which header carries the request id?", "margaret", 75,
              labels=["question"],
              body="The docs say `X-Request-Id`; the gateway sends `X-Trace`."),
        issue("api-gateway", 219, "Health check times out behind the load balancer", "ken", 310,
              labels=["bug"], comments=[
                  ("ada", "What is the balancer's idle timeout?", 300),
                  ("ken", "Thirty seconds. The check holds its connection for sixty.", 298),
                  ("triage-bot", "This issue has had no activity for 10 days.", 58),
              ],
              body="`/healthz` answers locally and never through the balancer."),
    ],
    "docs-site": [
        issue("docs-site", 47, "Search finds nothing for words with a hyphen", "margaret", 95,
              labels=["bug"], comments=[
                  ("ada", "The tokenizer splits on it. I will look at the index settings.", 90),
              ], assignees=["ada"],
              body="Searching for `rate-limit` finds no page; `rate limit` finds four."),
    ],
}

for repo, issues in repos.items():
    out = os.path.join(demo, "gh", repo)
    os.makedirs(out, exist_ok=True)
    def page(state):
        nodes = []
        for it in sorted((i for i in issues if i["state"] == state),
                         key=lambda i: i["updatedAt"], reverse=True):
            row = {k: v for k, v in it.items() if k != "body"}
            # A list is given the end of each conversation, and who wrote it, not the words.
            row["comments"] = {
                "totalCount": it["comments"]["totalCount"],
                "nodes": [{"authorAssociation": c["authorAssociation"], "author": c["author"]}
                          for c in it["comments"]["nodes"][-5:]],
            }
            nodes.append(row)
        return {"data": {
            "repository": {"hasIssuesEnabled": True, "issues": {
                "totalCount": len(nodes),
                "pageInfo": {"hasNextPage": False, "endCursor": None},
                "nodes": nodes,
            }},
            "viewer": {"login": "ada"},
        }}
    for name, state in (("issues-open.json", "OPEN"), ("issues-closed.json", "CLOSED")):
        with open(os.path.join(out, name), "w") as f:
            json.dump(page(state), f, indent=1)
    for it in issues:
        with open(os.path.join(out, f"issue-{it['number']}.json"), "w") as f:
            json.dump({"data": {"repository": {"issue": it}}}, f, indent=1)
    with open(os.path.join(out, "labels.json"), "w") as f:
        json.dump([{"name": name, "color": color} for name, color in LABELS.items()], f, indent=1)
    with open(os.path.join(out, "assignees.json"), "w") as f:
        json.dump({"data": {"repository": {"assignableUsers": {
            "nodes": [{"login": login} for login in ("ada", "hedy", "grace")]}}}}, f, indent=1)
print("  tasks for weather-cli, api-gateway and docs-site under", os.path.join(demo, "gh"))
EOF
}

# The demo projects, into the profile the app is running on. The app makes the database on its
# first start, so this comes after that; the sidebar reads the projects again when the window
# is next focused, so nothing needs restarting.
# What the clone dialog lists: the account's repositories, as `gh api graphql` would answer
# for them — the three demo projects among them, so they say "Already added" — and what a
# search for "weather" finds on the forge.
demo_repositories() {
  python3 - "$DEMO/gh" <<'PY'
import datetime, json, sys
out = sys.argv[1]
# When each was last pushed, counted back from now: a fixed date reads as "5w ago" a month on.
def ago(hours):
    then = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(hours=hours)
    return then.strftime("%Y-%m-%dT%H:%M:%SZ")
def repo(name, desc, lang, pushed, private=False, fork=None, archived=False):
    owner, short = name.split("/")
    return {
        "nameWithOwner": name, "description": desc,
        "url": f"https://github.com/{name}", "sshUrl": f"git@github.com:{name}.git",
        "isPrivate": private, "isFork": fork is not None, "isArchived": archived,
        "hasIssuesEnabled": True, "pushedAt": pushed,
        "primaryLanguage": {"name": lang} if lang else None,
        "parent": {"nameWithOwner": fork, "url": f"https://github.com/{fork}",
                   "sshUrl": f"git@github.com:{fork}.git"} if fork else None,
    }
rows = [
    repo("yardsort-demo/weather-cli", "Today's weather for a city, in one line", "JavaScript", ago(5)),
    repo("yardsort-demo/api-gateway", "Routes, rate limits and auth in front of the services", "Go", ago(11)),
    repo("yardsort-demo/weather-api", "The forecast service weather-cli talks to", "Rust", ago(26)),
    repo("yardsort-demo/docs-site", "The documentation site", "TypeScript", ago(61)),
    repo("yardsort-demo/infra", "Terraform for everything", "HCL", ago(6 * 24 + 3), private=True),
    repo("yardsort-demo/awesome-cli-tools", "A curated list of command-line tools", None, ago(13 * 24 + 7), fork="cli-tools/awesome-cli-tools"),
    repo("yardsort-demo/mobile-app", "The app, before it moved to the monorepo", "Kotlin", ago(330 * 24), archived=True),
    repo("yardsort-demo/design-tokens", None, "CSS", ago(434 * 24)),
]
json.dump({"data": {"viewer": {"login": "demo", "repositories": {
    "totalCount": len(rows), "pageInfo": {"hasNextPage": False, "endCursor": "Y3Vyc29y"},
    "nodes": rows}}}}, open(f"{out}/repositories.json", "w"), indent=2)
def item(name, desc, lang, pushed, private=False):
    return {"full_name": name, "description": desc, "html_url": f"https://github.com/{name}",
            "clone_url": f"https://github.com/{name}.git", "ssh_url": f"git@github.com:{name}.git",
            "private": private, "fork": False, "archived": False, "has_issues": True,
            "pushed_at": pushed, "language": lang}
json.dump({"total_count": 3, "incomplete_results": False, "items": [
    item("open-meteo/weather-widgets", "Embeddable weather widgets", "TypeScript", ago(37)),
    item("acme-platform/weather-ingest", "Pulls station readings into the lake", "Python", ago(70), private=True),
    item("someone/weather-cli-plugins", None, "JavaScript", ago(9 * 24)),
]}, open(f"{out}/search.json", "w"), indent=2)
PY
  echo "  repositories for the clone dialog in $DEMO/gh"
}

# What the Usage view's Token usage tab shows: a month of session logs for Claude Code, Codex and
# Grok, in the throwaway folders the launch line points them at, so nothing of your own is read.
# Counted back from today, so the chart always ends now. The figures are made up; the same ones
# every time.
demo_usage() {
  rm -rf "$SHOT/claude/projects" "$SHOT/codex/sessions" "$SHOT/grok/sessions"
  python3 - "$SHOT" "$DEMO" <<'PY'
import datetime, json, os, random, sys, urllib.parse
shot, demo = sys.argv[1], sys.argv[2]
random.seed(7)
now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
iso = lambda t: t.strftime("%Y-%m-%dT%H:%M:%SZ")
places = [
    f"{demo}/wt/weather-cli/add-imperial-option-shows",
    f"{demo}/wt/weather-cli/celsius-fahrenheit",
    f"{demo}/repos/api-gateway",
    f"{demo}/repos/docs-site",
]
def days():
    for back in range(29, -1, -1):
        day = now - datetime.timedelta(days=back)
        # Quieter at the weekend, as work is.
        yield back, day, (0.35 if day.weekday() >= 5 else 1.0) * random.uniform(0.5, 1.4)

# Claude Code: one transcript for each folder, an assistant line for each model call.
for index, cwd in enumerate(places):
    folder = os.path.join(shot, "claude", "projects", cwd.replace("/", "-"))
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, f"demo-session-{index}.jsonl"), "w") as out:
        for back, day, busy in days():
            if (back + index) % 3 == 2:
                continue
            for call in range(3):
                at = day - datetime.timedelta(minutes=17 * call + 5 * index)
                model = "claude-opus-5-5" if (back + call + index) % 3 else "claude-sonnet-5-5"
                usage = {
                    "input_tokens": int(9_000 * busy),
                    "cache_read_input_tokens": int(260_000 * busy),
                    "cache_creation_input_tokens": int(21_000 * busy),
                    "output_tokens": int(11_000 * busy),
                }
                out.write(json.dumps({
                    "type": "assistant", "timestamp": iso(at), "cwd": cwd,
                    "requestId": f"req_demo_{index}_{back}_{call}",
                    "message": {"id": f"msg_demo_{index}_{back}_{call}", "model": model, "usage": usage},
                }) + "\n")

# Codex: a rollout a day, with the plan's limits as it last heard them in the newest.
for back, day, busy in days():
    if back % 4 == 3:
        continue
    cwd = places[back % len(places)]
    folder = os.path.join(shot, "codex", "sessions", day.strftime("%Y"), day.strftime("%m"), day.strftime("%d"))
    os.makedirs(folder, exist_ok=True)
    lines = [
        {"timestamp": iso(day), "type": "session_meta", "payload": {"id": f"demo-{back}", "cwd": cwd}},
        {"timestamp": iso(day), "type": "turn_context",
         "payload": {"model": "gpt-6-sol" if back % 3 else "gpt-5.6-terra", "cwd": cwd}},
    ]
    for call in range(4):
        lines.append({"timestamp": iso(day - datetime.timedelta(minutes=9 * call)), "type": "token_usage_record",
                      "payload": {"response_id": f"resp_demo_{back}_{call}", "usage": {
                          "input_tokens": int(310_000 * busy), "cached_input_tokens": int(270_000 * busy),
                          "output_tokens": int(9_500 * busy)}}})
    if back == 0:
        at = now - datetime.timedelta(minutes=15)
        reset = lambda minutes: int((now + datetime.timedelta(minutes=minutes)).timestamp())
        lines.append({"timestamp": iso(at), "type": "event_msg", "payload": {"type": "token_count", "info": {},
                      "rate_limits": {"plan_type": "pro",
                                      "primary": {"used_percent": 32.0, "window_minutes": 300, "resets_at": reset(181)},
                                      "secondary": {"used_percent": 58.0, "window_minutes": 10080, "resets_at": reset(3 * 1440 + 420)}}}})
    with open(os.path.join(folder, f"rollout-demo-{back}.jsonl"), "w") as out:
        out.write("\n".join(json.dumps(line) for line in lines) + "\n")

# Grok: one session, a turn every third day. Its models have no price here, so tokens only.
cwd = places[2]
folder = os.path.join(shot, "grok", "sessions", urllib.parse.quote(cwd, safe=""), "demo-session")
os.makedirs(folder, exist_ok=True)
turns = [{"turnNumber": number, "endedAt": iso(day), "primaryModelId": "grok-5",
          "inputTokens": int(240_000 * busy), "cachedReadTokens": int(190_000 * busy), "outputTokens": int(7_000 * busy)}
         for number, (back, day, busy) in enumerate(days()) if back % 3 == 0]
json.dump({"turns": turns}, open(os.path.join(folder, "usage.json"), "w"), indent=1)
PY
  echo "  a month of token usage for Claude Code, Codex and Grok under $SHOT"
}

# What the Schedules view shows, as SQL: six schedules across the demo projects, in each kind
# of "when" and in the states the view can show — on, waiting for approval, off — one of them
# making a new workspace for each run, with the
# history each would have by now. Times are worked out from now, on this machine's clock, so the
# weekday schedule's lines fall on weekdays at nine whenever the shot is taken.
#
# The app fires what is due while it is open, and these are real rows: left open, it will run
# the tests they name. The review among them comes due on Mondays at eight, and would start a
# reviewer in the demo worktree; the upkeep comes due on Sundays at three, and would make a
# workspace in api-gateway. Close the app once the shots are taken.
demo_schedules() {
  python3 - <<'EOF'
import json
from datetime import datetime, timedelta

now = datetime.now().replace(second=0, microsecond=0)
ms = lambda moment: int(moment.timestamp() * 1000)
at = lambda day, hour: day.replace(hour=hour, minute=0)
text = lambda value: "NULL" if value is None else "'" + str(value).replace("'", "''") + "'"
clock = lambda hour, minute=0: {"hour": hour, "minute": minute}

weekday = lambda day: day.weekday() < 5
monday = lambda day: day.weekday() == 0
fortnight = lambda day: day.day in (1, 15)

def before(wanted, hour, count):
    """The last `count` times a `wanted` day came to `hour` o'clock, newest first."""
    times, day = [], now
    while len(times) < count:
        if wanted(day) and at(day, hour) <= now:
            times.append(at(day, hour))
        day -= timedelta(days=1)
    return times

def after(wanted, hour):
    """The next time a `wanted` day comes to `hour` o'clock."""
    day = now
    while not (wanted(day) and at(day, hour) > now):
        day += timedelta(days=1)
    return at(day, hour)

schedules, lines = [], []

def schedule(key, name, kind, target, project, workspace, spec, next_at, *, inputs=None,
             missed="run_once", notify="failure", enabled=True, keep=None):
    # `keep` is for a schedule that makes a workspace for each run: it names no workspace, and
    # `workspace` is then what its workspaces are called.
    place = f"demo-{project}-{'pr' if workspace == 'celsius-fahrenheit' else 'local'}"
    place = "NULL" if keep else f"'{place}'"
    schedules.append(
        f"('demo-schedule-{key}', {text(name)}, '{kind}', '{target}', 'demo-{project}', "
        f"{place}, '{workspace}', {text(json.dumps(inputs or {}))}, {text(json.dumps(spec))}, "
        f"'{missed}', '{notify}', {int(enabled)}, {'NULL' if next_at is None else ms(next_at)}, "
        f"'app', {ms(now)}, {ms(now)}, {int(bool(keep))}, {keep or 5})")

def line(key, due, result, *, fired=None, manual=False, run=None, waiting=False):
    number = len(lines) + 1
    fired = fired or due
    # A run's ending is kept on its line after the run itself is pruned, so all but one of
    # these name runs the profile does not have.
    lines.append(
        f"('demo-schedule-line-{number}', 'demo-schedule-{key}', {ms(due)}, {ms(fired)}, "
        f"'started', {int(manual)}, '{run or f'demo-scheduled-run-{number}'}', NULL, "
        f"{text(result)}, {'NULL' if result is None else ms(fired)}, {int(waiting)})")

# A week and a half of mornings, one of them failed and run again by hand, one caught up on
# when the app was opened late.
schedule("morning", "Morning unit tests", "test", "unit-tests", "weather-cli", "local",
         {"kind": "weekly", "days": ["mon", "tue", "wed", "thu", "fri"], "time": clock(9)},
         after(weekday, 9))
for index, due in enumerate(before(weekday, 9, 7)):
    if index == 2:
        again = due + timedelta(minutes=24)
        line("morning", again, "passed", manual=True)
    late = timedelta(hours=1, minutes=42) if index == 4 else timedelta()
    line("morning", due, "failed" if index == 2 else "passed", fired=due + late)

schedule("node", "Node version on the branch", "test", "version-check", "weather-cli",
         "celsius-fahrenheit", {"kind": "every", "minutes": 120}, now + timedelta(hours=1))
for index in range(4):
    line("node", now - timedelta(hours=1 + 2 * index), "failed" if index == 0 else "passed")

schedule("readme", "README is there", "test", "readme", "api-gateway", "local",
         {"kind": "cron", "expr": "0 8 1,15 * *"}, after(fortnight, 8), enabled=False,
         notify="never")
for due in before(fortnight, 8, 2):
    line("readme", due, "passed")

schedule("review", "Review the pull request", "workflow", "code-review", "weather-cli",
         "celsius-fahrenheit", {"kind": "weekly", "days": ["mon"], "time": clock(8)},
         after(monday, 8), inputs={"reviewer": "claude", "focus": "The rounding in src/units.js"},
         missed="skip", notify="always")
for due in before(monday, 8, 2):
    line("review", due, "succeeded")

# The one the shot opens: it makes a workspace for each run and keeps three. The workspaces of
# its three runs so far have been archived or deleted since, so none is there now and the demo
# projects need no worktrees for it. It comes due on Sundays at three in the morning, and would
# then make one in api-gateway and start an agent there.
sunday = lambda day: day.weekday() == 6
schedule("upkeep", "Weekly upkeep", "workflow", "software-factory", "api-gateway", "upkeep",
         {"kind": "weekly", "days": ["sun"], "time": clock(3)}, after(sunday, 3),
         inputs={"task": "Update the dependencies and fix what breaks", "agent": "claude",
                 "reviewer": "claude"},
         keep=3)
for index, due in enumerate(before(sunday, 3, 3)):
    line("upkeep", due, "failed" if index == 1 else "succeeded")

# A `once` whose time came a quarter of an hour ago. Its run is the seeded one that waits for
# approval, so the schedule reads "waiting for approval" and the sidebar row counts it.
tried = now - timedelta(minutes=15)
schedule("branch", "Try the branch's unit tests", "test", "unit-tests", "weather-cli",
         "celsius-fahrenheit", {"kind": "once", "at": ms(tried)}, None, enabled=False)
line("branch", tried, None, run="demo-run-5", waiting=True)

print("INSERT INTO schedules (id, name, target_kind, target_id, project_id, workspace_id, "
      "workspace_name, inputs, spec, missed, notify, enabled, next_at, created_by, created_at, "
      "updated_at, new_workspace, keep) VALUES\n  " + ",\n  ".join(schedules) + ";")
print("INSERT INTO schedule_runs (id, schedule_id, due_at, fired_at, outcome, manual, run_id, "
      "note, result, notified_at, told_waiting) VALUES\n  " + ",\n  ".join(lines) + ";")
EOF
}

# What the Triggers view shows, as SQL: five triggers across the demo projects — three of the
# presets on the pull request's workspace, a custom event in weather-cli, and one switched off in
# api-gateway — with the history each would have by now. "Fix failing checks" has had its three
# runs on pull request #12 and stopped, so it reads "needs you" and the sidebar row counts it.
#
# These are real rows, like the schedules: the app watches #12 through the stand-in `gh` while it
# is open. Its watch is written as already having seen what the stand-in answers, since the
# review and the comment there are newer than the triggers and would otherwise be news at the
# first look; so nothing here fires on its own. A `ys workspace done` in the worktree would; close
# the app once the shots are taken.
demo_triggers() {
  DEMO="$DEMO" python3 - <<'EOF'
import json, os
from datetime import datetime, timedelta

now = datetime.now().replace(second=0, microsecond=0)
ms = lambda moment: int(moment.timestamp() * 1000)
text = lambda value: "NULL" if value is None else "'" + str(value).replace("'", "''") + "'"
ago = lambda **delta: now - timedelta(**delta)
pr = {"number": "12", "url": "https://github.com/yardsort-demo/weather-cli/pull/12",
      "title": "Add a Celsius/Fahrenheit converter and imperial output"}

triggers, fires = [], []

def trigger(key, name, events, target_kind, target, project, workspace, *, preset=None,
            filters=None, inputs=None, quiet_ms=0, cap=3, notify="failure", enabled=True,
            created_by="app", saved=None):
    place = f"demo-{project}-{'pr' if workspace == 'celsius-fahrenheit' else 'local'}"
    saved = ms(saved or ago(days=9))
    triggers.append(
        f"('demo-trigger-{key}', {text(name)}, {text(preset)}, 'demo-{project}', '{place}', "
        f"'{workspace}', NULL, {text(json.dumps(events))}, {text(json.dumps(filters or {}))}, "
        f"'{target_kind}', '{target}', {text(json.dumps(inputs or {}))}, {quiet_ms}, {cap}, "
        f"'{notify}', {int(enabled)}, {saved}, '{created_by}', {saved}, {saved})")

def fire(key, subject, event, first, outcome, *, count=1, quiet=timedelta(), took=timedelta(),
         facts=None, result=None, note=None, counted=None, run=True):
    number = len(fires) + 1
    decided = first + quiet
    facts = {"kind": event, **(facts or {})}
    # As with the schedules, a line keeps its run's ending after the run itself is pruned, so
    # these name runs the profile does not have.
    run_id = f"demo-triggered-run-{number}" if run and outcome == "started" else None
    counted = outcome == "started" if counted is None else counted
    fires.append(
        f"('demo-trigger-fire-{number}', 'demo-trigger-{key}', '{subject}', '{event}', {count}, "
        f"{ms(first)}, {ms(decided)}, {ms(decided)}, '{outcome}', {text(json.dumps(facts))}, 0, "
        f"{text(run_id)}, {text(note)}, {int(counted)}, {text(result)}, "
        f"{'NULL' if result is None and outcome == 'started' else ms(decided + took)}, 0)")

on_pr = "pr:12"
here = "workspace:demo-weather-cli-pr"

# The one the shot opens: reviews from others, each burst two minutes quiet before one run.
trigger("reviews", "Address reviews", ["pr.review", "pr.comment"], "workflow",
        "address-review", "weather-cli", "celsius-fahrenheit", preset="address-reviews",
        quiet_ms=120_000)
fire("reviews", on_pr, "pr.comment", ago(hours=1, minutes=24), "started", count=3,
     quiet=timedelta(minutes=2), took=timedelta(minutes=11), result="succeeded",
     facts={**pr, "reviews": "1", "comments": "2", "authors": "grace",
            "summary": "1 review and 2 comments from grace"})
fire("reviews", on_pr, "pr.review", ago(days=1, hours=3), "started",
     quiet=timedelta(minutes=2), took=timedelta(minutes=7), result="succeeded",
     facts={**pr, "comments": "1", "authors": "hedy", "summary": "1 comment from hedy"})

# Three rounds of failing checks on #12, then it stopped to ask.
trigger("checks", "Fix failing checks", ["pr.checks_failed"], "workflow", "fix-checks",
        "weather-cli", "celsius-fahrenheit", preset="fix-checks")
for index, (hours, result) in enumerate([(30, "succeeded"), (26, "failed"), (8, "succeeded")]):
    fire("checks", on_pr, "pr.checks_failed", ago(hours=hours), "started",
         took=timedelta(minutes=9 + index * 4), result=result,
         facts={**pr, "summary": "1 check failed: package (macOS)"})
fire("checks", on_pr, "pr.checks_failed", ago(hours=2, minutes=40), "capped", counted=False,
     facts={**pr, "summary": "1 check failed: package (macOS)"},
     note="It has started 3 runs for this, as many as it may. Reset it to let it go on.")

trigger("smoke", "Smoke test when the work is done", ["workspace.done"], "workflow",
        "smoke-then-tell", "weather-cli", "celsius-fahrenheit", preset="smoke-when-done",
        inputs={"suite": "unit-tests"})
fire("smoke", here, "workspace.done", ago(hours=5, minutes=12), "started",
     took=timedelta(minutes=3), result="succeeded",
     facts={"note": "Converter and --units imperial done, tests added"})
fire("smoke", here, "workspace.done", ago(days=2, hours=1), "started",
     took=timedelta(minutes=4), result="failed",
     facts={"note": "First pass at the converter"})

# A custom event, raised by the agent from the instructions in AGENTS.md.
trigger("units", "Unit tests when the units table changes", ["custom"], "test", "unit-tests",
        "weather-cli", "local", filters={"names": ["units-table"]}, created_by="cli",
        notify="always")
fire("units", "workspace:demo-weather-cli-local", "custom.units-table", ago(hours=3, minutes=5),
     "started", took=timedelta(seconds=40), result="passed",
     facts={"name": "units-table", "note": "Added knots and Beaufort"})

trigger("gateway", "Review when the work is done", ["workspace.done"], "workflow",
        "review-branch", "api-gateway", "local", preset="review-when-done",
        inputs={"reviewer": "codex"}, enabled=False, notify="never")
fire("gateway", "workspace:demo-api-gateway-local", "workspace.done", ago(days=6), "started",
     took=timedelta(minutes=14), result="succeeded",
     facts={"note": "Rate limit per key, with tests"})

# The pull request's watch, as a look at it a minute ago left it.
answer = json.load(open(os.path.join(os.environ["DEMO"], "gh", "weather-cli", "watch-12.json")))
look = answer["data"]["repository"]["pullRequest"]
seen = sorted([f"review:{r['databaseId']}" for r in look["reviews"]["nodes"]]
              + [f"comment:{c['databaseId']}" for c in look["comments"]["nodes"]])
print("INSERT INTO pr_watches (workspace_id, seeded, number, closed, branch, draft, head, seen, "
      f"looked_at) VALUES ('demo-weather-cli-pr', 1, 12, 0, {text(look['headRefName'])}, 0, "
      f"{text(look['headRefOid'])}, {text(json.dumps(seen))}, {ms(ago(minutes=1))});")
print("INSERT INTO triggers (id, name, preset, project_id, workspace_id, workspace_name, "
      "session_id, events, filters, target_kind, target_id, inputs, quiet_ms, cap, notify, "
      "enabled, since, created_by, created_at, updated_at) VALUES\n  "
      + ",\n  ".join(triggers) + ";")
print("INSERT INTO trigger_fires (id, trigger_id, subject, event, events_count, first_at, due_at, "
      "decided_at, outcome, facts, depth, run_id, note, counted, result, notified_at, "
      "told_waiting) VALUES\n  " + ",\n  ".join(fires) + ";")
EOF
}

seed() {
  command -v sqlite3 >/dev/null || { echo "seed needs sqlite3." >&2; exit 1; }
  command -v python3 >/dev/null || { echo "seed needs python3." >&2; exit 1; }
  local db="$SHOT/data/yardsort.db"
  if [ ! -f "$db" ]; then
    echo "No database at $db yet: start the app with the line 'setup' printed first." >&2
    exit 1
  fi
  if [ "$(sqlite3 "$db" "SELECT count(*) FROM projects WHERE removed = 0")" != 0 ]; then
    echo "The profile already has projects; nothing added." >&2
    exit 1
  fi
  local now hour
  now=$(date +%s000)
  hour=$((3600 * 1000))
  # When each seeded run happened, so the Tests view shows ages like "2h ago", newest first.
  local t_15m=$((now - hour / 4)) t_1h=$((now - hour)) t_2h=$((now - 2 * hour))
  local t_4h=$((now - 4 * hour)) t_6h=$((now - 6 * hour))
  sqlite3 "$db" <<EOF
INSERT INTO projects (id, name, root_path, sort_order, created_at) VALUES
  ('demo-weather-cli', 'weather-cli', '$DEMO/repos/weather-cli', 0, $now),
  ('demo-api-gateway', 'api-gateway', '$DEMO/repos/api-gateway', 1, $now),
  ('demo-docs-site', 'docs-site', '$DEMO/repos/docs-site', 2, $now);
INSERT INTO workspaces (id, project_id, kind, name, path, branch, base_branch, created_at) VALUES
  ('demo-weather-cli-local', 'demo-weather-cli', 'local', 'local', '$DEMO/repos/weather-cli', NULL, NULL, $now),
  ('demo-weather-cli-pr', 'demo-weather-cli', 'worktree', 'celsius-fahrenheit', '$DEMO/wt/weather-cli/celsius-fahrenheit', 'ys/celsius-fahrenheit', 'main', $now),
  ('demo-api-gateway-local', 'demo-api-gateway', 'local', 'local', '$DEMO/repos/api-gateway', NULL, NULL, $now),
  ('demo-docs-site-local', 'demo-docs-site', 'local', 'local', '$DEMO/repos/docs-site', NULL, NULL, $now);
-- The workspace on the pull request's branch was started from the task that asked for it, so
-- the Tasks view names it under that task's row.
INSERT INTO workspace_tasks (workspace_id, source, repo, key, url, title, created_at) VALUES
  ('demo-weather-cli-pr', 'github', 'github.com/yardsort-demo/weather-cli', '#9',
   'https://github.com/yardsort-demo/weather-cli/issues/9', 'Print the temperature in Fahrenheit', $now);
-- The welcome tour wants no screenshot of its own but the onboarding one, taken by hand.
INSERT OR REPLACE INTO ui_state (key, value) VALUES ('onboarding.welcomeSeen', 'true');
-- A handful of runs so the Tests view shows real verdicts: two tests in weather-cli (passed,
-- one of them across its worktree too), one in api-gateway, and one still waiting for approval
-- in the worktree, which is the sidebar row's count; a schedule started that one (see
-- demo_schedules). The definition and hash are stand-ins: the view reads the file from the
-- repository for the verdict, the run row only for the status.
INSERT INTO test_runs
  (id, project_id, workspace_id, workspace_name, test_id, test_name, definition, content_hash,
   inputs, status, requested_by, created_at, started_at, ended_at) VALUES
  ('demo-run-1', 'demo-weather-cli', 'demo-weather-cli-local', 'local',
   'version-check', 'Node is new enough to run', 'id: version-check', 'seed1',
   '{}', 'passed', 'app', $t_2h, $t_2h, $t_2h),
  ('demo-run-2', 'demo-weather-cli', 'demo-weather-cli-local', 'local',
   'unit-tests', 'The test suite passes', 'id: unit-tests', 'seed2',
   '{}', 'passed', 'cli', $t_4h, $t_4h, $t_4h),
  ('demo-run-3', 'demo-weather-cli', 'demo-weather-cli-pr', 'celsius-fahrenheit',
   'version-check', 'Node is new enough to run', 'id: version-check', 'seed3',
   '{}', 'failed', 'cli', $t_1h, $t_1h, $t_1h),
  ('demo-run-4', 'demo-api-gateway', 'demo-api-gateway-local', 'local',
   'readme', 'The service README is present', 'id: readme', 'seed4',
   '{}', 'passed', 'workflow', $t_6h, $t_6h, $t_6h),
  ('demo-run-5', 'demo-weather-cli', 'demo-weather-cli-pr', 'celsius-fahrenheit',
   'unit-tests', 'The test suite passes', 'id: unit-tests', 'seed5',
   '{}', 'awaiting_approval', 'app', $t_15m, NULL, NULL);
EOF
  demo_schedules | sqlite3 "$db"
  demo_triggers | sqlite3 "$db"
  echo "Added weather-cli, api-gateway and docs-site to $db, and marked the welcome tour seen."
  echo "Focus the window to see them."
}

# --------------------------------------------------------------------------------------------

# Hyprland works in logical pixels and grim writes device pixels, so the window has to be sized
# WIDTH/scale by HEIGHT/scale for the capture to come out at exactly the size of the set.
shoot() {
  local name=${1:-}
  for tool in hyprctl grim jq; do
    command -v "$tool" >/dev/null || { echo "shoot needs $tool." >&2; exit 1; }
  done
  if [[ ! "$name" =~ ^[a-z0-9][a-z0-9-]*$ ]]; then
    echo "Use a screenshot name containing only lowercase letters, digits and hyphens." >&2
    exit 1
  fi

  # Which window to shoot is decided by the profile behind it, never by the title or by which
  # one happens to be focused: an ordinary copy of Yardsort is also called "Yardsort", and one
  # was captured that way once — real projects, real paths and all.
  local pid candidate
  for candidate in $(hyprctl clients -j | jq -r '.[] | select(.title == "Yardsort") | .pid'); do
    if tr '\0' '\n' <"/proc/$candidate/environ" 2>/dev/null |
      grep -qxF "YARDSORT_DATA_DIR=$SHOT/data"; then
      pid=$candidate
      break
    fi
  done
  if [ -z "${pid:-}" ]; then
    echo "No Yardsort window is running on the throwaway profile ($SHOT/data)." >&2
    echo "Run 'scripts/screenshots.sh setup' and start the app with the line it prints." >&2
    exit 1
  fi

  local scale logical_w logical_h window
  scale=$(hyprctl monitors -j | jq -r '[.[] | select(.focused)][0].scale')
  logical_w=$(awk -v w="$WIDTH" -v s="$scale" 'BEGIN { printf "%d", w / s }')
  logical_h=$(awk -v h="$HEIGHT" -v s="$scale" 'BEGIN { printf "%d", h / s }')
  window="address:$(hyprctl clients -j | jq -r ".[] | select(.pid == $pid) | .address")"

  # grim captures a region of the screen, not a window, so whatever is on top is what lands in
  # the file. Raise the target first.
  dispatch "hl.dsp.focus({ window = \"$window\" })" focuswindow "$window"

  # Omarchy gives every window a little transparency, and through it whatever is behind — a
  # terminal with your own work in it — shows faintly in every dark area of the shot. A rule
  # makes Yardsort windows opaque for this session; the next config reload drops it. Older
  # Hyprlands have no `eval`, and there the fallback is to put nothing behind the window.
  hyprctl eval 'hl.window_rule({ match = { title = "^Yardsort$" }, opacity = "1.0 1.0" })' \
    >/dev/null 2>&1 || echo "Note: could not make the window opaque; keep an empty workspace behind it." >&2

  # A tiled window cannot be given an exact size, so float it first.
  dispatch "hl.dsp.window.float({ window = \"$window\", action = \"enable\" })" \
    setfloating "$window"
  dispatch "hl.dsp.window.resize({ window = \"$window\", x = $logical_w, y = $logical_h })" \
    resizewindowpixel "exact $logical_w $logical_h,$window"
  dispatch "hl.dsp.window.center({ window = \"$window\" })" centerwindow "$window"
  sleep 0.5

  local x y w h
  read -r x y w h < <(hyprctl clients -j |
    jq -r ".[] | select(.pid == $pid) | \"\(.at[0]) \(.at[1]) \(.size[0]) \(.size[1])\"")
  if [ "$w" != "$logical_w" ] || [ "$h" != "$logical_h" ]; then
    echo "Note: the window measures ${w}x${h}, not ${logical_w}x${logical_h}." >&2
    echo "A maximised or fullscreen window cannot be given an exact size — leave it a normal" >&2
    echo "window and run this again." >&2
  fi

  if [ "$name" = size ]; then
    awk -v x="$x" -v y="$y" -v w="$w" -v h="$h" -v s="$scale" \
      'BEGIN { printf "at %d,%d  %dx%d logical  ->  %dx%d captured\n", x, y, w, h, w * s, h * s }'
    return
  fi

  # Keep the pointer, chart hover cards and tooltips out of the capture: below the window when
  # the screen has room there, else in its bottom-left corner, where nothing reacts to a hover.
  local screen_h cx cy
  screen_h=$(hyprctl monitors -j | jq -r '[.[] | select(.focused)][0].height')
  cx=$((x + w / 2))
  if [ $((y + h + 24)) -lt "$(awk -v h="$screen_h" -v s="$scale" 'BEGIN { printf "%d", h / s }')" ]; then
    cy=$((y + h + 24))
  else
    cx=$((x + 20))
    cy=$((y + h - 80))
  fi
  dispatch "hl.dsp.cursor.move({ x = $cx, y = $cy })" movecursor "$cx" "$cy"
  sleep 0.2
  grim -g "$x,$y ${w}x${h}" "$repo/docs/images/$name.png"
  echo "docs/images/$name.png  $(file -b "$repo/docs/images/$name.png" | grep -o '[0-9]* x [0-9]*' | tr -d ' ')" \
    "  (the set is ${WIDTH}x${HEIGHT})"
}

case "${1:-}" in
  setup) setup ;;
  seed) seed ;;
  usage) demo_usage ;;
  shoot) shift; shoot "${1:?usage: scripts/screenshots.sh shoot <name>}" ;;
  size) shoot size ;;
  clean) rm -rf "$SHOT" "$AGENTS" "$DEMO"; echo "Removed $SHOT, $AGENTS and $DEMO." ;;
  -h | --help | "") usage ;;
  *) echo "Unknown command: $1" >&2; usage 2 ;;
esac
