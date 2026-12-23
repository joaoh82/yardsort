//! This program as a host: one with no window (`remote_host::windowless`), and what only an
//! operator's program has around it, its dashboard and its log.

use std::ops::Deref;
use std::sync::{Arc, Mutex};

use remote_host::account::{self, Home, LetIn, Remote, Request};
use remote_host::windowless::Windowless;
use yardsort_core::remote::host::CredentialStore;
use yardsort_core::remote::serve::Context;
use yardsort_core::settings::SettingsFile;
use yardsort_core::store::Store;

use crate::profile::Profile;

pub struct HostHome {
    pub profile: Profile,
    host: Arc<Windowless>,
    /// The dashboard, while it is served (`dashboard.rs`).
    pub dashboard: Mutex<Option<host_dashboard::Dashboard>>,
}

impl HostHome {
    /// The records alone, for a command that needs no terminals: signing in and out.
    pub fn open(profile: Profile) -> Result<Arc<Self>, String> {
        let host = Windowless::open(profile.place(), None)?;
        Ok(Self::around(profile, host))
    }

    /// The host `serve` started.
    pub fn around(profile: Profile, host: Arc<Windowless>) -> Arc<Self> {
        Arc::new(Self {
            profile,
            host,
            dashboard: Mutex::new(None),
        })
    }
}

impl Deref for HostHome {
    type Target = Windowless;

    fn deref(&self) -> &Windowless {
        &self.host
    }
}

impl Home for HostHome {
    fn remote(&self) -> &Remote {
        self.host.remote()
    }

    fn store(&self) -> &Store {
        self.host.store()
    }

    fn settings(&self) -> &SettingsFile {
        self.host.settings()
    }

    fn credentials(&self) -> account::Result<Box<dyn CredentialStore>> {
        self.host.credentials()
    }

    fn serve(&self, f: &mut dyn FnMut(&Context<'_>)) {
        self.host.serve(f);
    }

    fn asked(&self, request: Request) {
        self.host.asked(request);
    }

    fn let_in(&self, device: LetIn) {
        // In the service's log too: with nobody at a screen here, that is where it is seen.
        println!(
            "Let in {}, a device of this computer's account.",
            device.device_name
        );
        self.host.let_in(device);
    }
}
