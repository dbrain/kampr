use super::{App, unix_now};
use crate::admin::{Act, Admin, Drawn, Section, Seen, Took};
use crate::mouse::Click;
use crossterm::event::KeyEvent;
use kampr_client::admin::PushRule;
use kampr_client::{Role, Via};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use tokio::sync::oneshot;

/// This device's mutes, asked for at each greeting.
pub(super) type Hushing = Option<oneshot::Receiver<Vec<PushRule>>>;

impl App {
    pub(super) fn open_admin(&mut self, section: Section) {
        let role = crate::admin::role(&self.client.state());
        self.admin = Some(Admin::open(self.client.session(), section, role));
    }

    pub(super) fn open_pair_device(&mut self) {
        self.open_admin(Section::Pair);
        if crate::admin::role(&self.client.state()) == Role::Full {
            self.admin_does(Act::Mint(Role::Full));
        }
    }

    pub(super) fn open_machine_tags(&mut self, node: &str) {
        self.open_admin(Section::Machines);
        self.admin_does(Act::Tag(node.into()));
    }

    /// Whether this hub keeps tags of its machines, and this device may set them.
    pub(super) fn tags_machines(&self) -> bool {
        let state = self.client.state();
        let caps = state.caps();
        caps.herd_tags && caps.manage && state.role.writes()
    }

    /// Runs `with` on the open panel and everything its rows are made of.
    fn with_admin<T>(&mut self, area: Rect, with: impl FnOnce(&mut Admin, &Seen<'_>) -> T) -> Option<T> {
        let admin = self.admin.as_mut()?;
        let state = self.client.state();
        let seen = Seen {
            state: &state,
            session: self.client.session(),
            now: unix_now(),
            toast: (self.alerts.delivery, self.alerts.delay),
            theme: self.options.theme,
            width: crate::admin::width(area),
        };
        Some(with(admin, &seen))
    }

    pub(super) fn admin_key(&mut self, key: KeyEvent) {
        let took = self.with_admin(self.admin_area, |admin, seen| admin.key(key, seen));
        self.admin_took(took);
    }

    /// A click or the wheel while the panel is up, and whether it was the panel's.
    pub(super) fn admin_clicked(&mut self, click: &Click) -> bool {
        if self.manage.active() || self.admin.is_none() {
            return false;
        }
        let took = match click {
            Click::Choose(spot) => self.with_admin(self.admin_area, |admin, seen| admin.clicked(*spot, seen)),
            Click::Dismiss => Some(Took::Close),
            Click::Wheel { up, .. } | Click::ArmedWheel { up, .. } => {
                self.with_admin(self.admin_area, |admin, _| {
                    admin.wheel(*up);
                    Took::Stay
                })
            }
            _ => return true,
        };
        self.admin_took(took);
        true
    }

    fn admin_took(&mut self, took: Option<Took>) {
        match took {
            None | Some(Took::Stay) => {}
            Some(Took::Close) => self.admin = None,
            Some(Took::Do(act)) => self.admin_does(act),
        }
    }

    fn admin_does(&mut self, act: Act) {
        let Some(mut admin) = self.admin.take() else {
            return;
        };
        match act {
            Act::Change(change, done) => admin.change(change, done),
            Act::Manage(op) => {
                if self.manage.sent(op.clone()) {
                    self.send_manage(op);
                }
            }
            Act::Approve(id, decision) => self.approve(&id, decision),
            Act::Mint(role) => admin.mint(role),
            Act::InviteMachine => admin.invite_machine(),
            Act::Copy(text) => {
                crate::osc52(&text);
                admin.say("copied".into());
            }
            Act::Tag(id) => {
                let tags = self.client.state().herd.node(&id).map(|node| node.tags.clone());
                if let Some(tags) = tags {
                    admin.tag(id, &tags);
                }
            }
            Act::Qr => admin.show_qr(),
            Act::Unfold(grant) => admin.unfold(grant),
        }
        self.admin = Some(admin);
    }

    pub(super) fn settle_admin(&mut self) {
        if let Some(rules) = self.hushing.as_mut().and_then(|asked| asked.try_recv().ok()) {
            self.alerts.hushed = rules;
            self.hushing = None;
        }
        let role = crate::admin::role(&self.client.state());
        let Some(admin) = self.admin.as_mut() else { return };
        admin.settle(role);
        if let Some(rules) = admin.rules() {
            self.alerts.hushed = rules.to_vec();
        }
        if admin.signed_out() {
            self.forget_herd();
            self.quit = true;
        }
    }

    /// The token is dead, so a saved herd still holding it would only be refused next time.
    fn forget_herd(&self) {
        let (Via::Profile { name }, Some(dir)) = (&self.client.session().via, &self.remembered) else {
            return;
        };
        if let Ok(mut config) = kampr_client::ClientConfig::load(dir) {
            config.profiles.remove(name);
            if config.default.as_ref() == Some(name) {
                config.default = None;
            }
            let _ = config.save(dir);
        }
    }

    pub(super) fn ask_hushed(&mut self) {
        if self.alerts.delivery == crate::alert::Delivery::Off {
            return;
        }
        let (answer, asked) = oneshot::channel();
        let session = self.client.session().clone();
        tokio::spawn(async move {
            if let Ok(rules) = crate::admin::hushed(&session).await {
                let _ = answer.send(rules);
            }
        });
        self.hushing = Some(asked);
    }

    pub(super) fn draw_admin(&mut self, area: Rect, buf: &mut Buffer) -> Option<Drawn> {
        self.admin_area = area;
        self.with_admin(area, |admin, seen| admin.render(seen, area, buf))
    }
}
