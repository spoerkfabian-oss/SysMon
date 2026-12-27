//! The parts of the tab "Processes" beside the programs: what starts after logging in, services, users.

use std::time::Duration;

use crate::autostart::Entry;
use crate::services::{Order, Service, ServiceId};
use crate::state::Effect;
use crate::users::Account;

/// Services and users are read again after this time while they are on the screen.
const REFRESH: Duration = Duration::from_secs(10);

/// What the tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Section {
    #[default]
    Programs,
    /// What starts after logging in.
    Login,
    Services,
    Users,
}

/// `None` in it stands for something that was not read yet.
#[derive(Debug, Default)]
pub(crate) struct System {
    pub(crate) section: Section,
    pub(crate) login: Option<Vec<Entry>>,
    pub(crate) services: Option<Result<Vec<Service>, String>>,
    pub(crate) accounts: Vec<Account>,
    pub(crate) search: String,
    /// The user must agree first.
    pub(crate) asking: Option<(Service, Order)>,
    /// Something is being switched, started or stopped.
    pub(crate) working: Option<String>,
    /// A problem.
    pub(crate) message: Option<String>,
    reading: bool,
    /// What is being read now is already out of date.
    outdated: bool,
    /// When it was read the last time.
    last: Option<Duration>,
}

impl System {
    pub(crate) fn show(&mut self, section: Section) -> Option<Effect> {
        if self.section != section {
            self.section = section;
            self.message = None;
            self.search.clear();
        }
        self.read()
    }

    /// Reads what is shown.
    pub(crate) fn read(&mut self) -> Option<Effect> {
        let effect = match self.section {
            Section::Programs => return None,
            Section::Login => Effect::ReadLogin,
            Section::Services => Effect::ReadServices,
            Section::Users => Effect::ReadUsers,
        };
        if self.reading {
            self.outdated = true;
            return None;
        }
        self.reading = true;
        Some(effect)
    }

    /// Reads it again if it is old. `now` is the time of a sample.
    pub(crate) fn tick(&mut self, now: Duration) -> Option<Effect> {
        let old = self
            .last
            .is_none_or(|last| now.saturating_sub(last) >= REFRESH);
        if self.reading || !old || matches!(self.section, Section::Programs | Section::Login) {
            return None;
        }
        self.last = Some(now);
        self.read()
    }

    /// Something was read.
    pub(crate) fn arrived(&mut self) -> Option<Effect> {
        self.reading = false;
        std::mem::take(&mut self.outdated).then(|| self.read())?
    }

    pub(crate) fn switch(&mut self, file: String, on: bool) -> Option<Effect> {
        if self.working.is_some() {
            return None;
        }
        self.working = Some("Saving …".into());
        self.message = None;
        Some(Effect::SwitchLogin(file, on))
    }

    /// Starting harms nothing. For everything else the user must agree.
    pub(crate) fn order(&mut self, id: &ServiceId, order: Order) -> Option<Effect> {
        let all = self.services.as_ref()?.as_ref().ok()?;
        let service = all.iter().find(|service| service.id == *id)?.clone();
        if self.working.is_some() || !service.orders().contains(&order) {
            return None;
        }
        self.asking = Some((service, order));
        match order {
            Order::Start => self.confirm(),
            Order::Stop | Order::Restart => None,
        }
    }

    pub(crate) fn confirm(&mut self) -> Option<Effect> {
        let (service, order) = self.asking.take()?;
        let word = match order {
            Order::Start => "Starting",
            Order::Stop => "Stopping",
            Order::Restart => "Restarting",
        };
        self.working = Some(format!("{word} “{}” …", service.title));
        self.message = None;
        Some(Effect::OrderService(service.id, order))
    }

    /// Something was changed, or not.
    pub(crate) fn done(&mut self, result: Result<(), String>) -> Option<Effect> {
        self.working = None;
        self.message = result.err();
        self.read()
    }
}
