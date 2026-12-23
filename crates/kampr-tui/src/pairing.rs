use crate::field::Field;
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::{Address, ClientConfig, DialError, HubOffer, Session};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Widget};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const DIAL: std::time::Duration = std::time::Duration::from_secs(10);

/// The code prompt for pairing with this machine's hub, and the pair request it sends.
///
/// The code comes from the hub's console (`kampr pair` waits for Enter there) or from any device
/// already signed in to it — the app's "Pair a device", or `prefix A` here — so the only thing this
/// side has to collect is the code itself.
pub struct Pairing {
    hub: HubOffer,
    code: Option<Field>,
    sending: bool,
    done: UnboundedSender<Result<Session, String>>,
    results: UnboundedReceiver<Result<Session, String>>,
}

pub enum Paired {
    Waiting,
    Failed(String),
    Ready(Session),
}

impl Pairing {
    pub fn new(hub: HubOffer) -> Self {
        let (done, results) = unbounded_channel();
        Self {
            hub,
            code: None,
            sending: false,
            done,
            results,
        }
    }

    pub fn hub(&self) -> &HubOffer {
        &self.hub
    }

    pub fn open(&mut self) {
        if !self.sending {
            self.code = Some(Field::default());
        }
    }

    /// Every key while the prompt is up is the prompt's.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let Some(code) = self.code.as_mut() else {
            return false;
        };
        if self.sending {
            if key.code == KeyCode::Esc {
                self.code = None;
            }
            return true;
        }
        match key.code {
            KeyCode::Esc => self.code = None,
            KeyCode::Char(' ') => {}
            KeyCode::Enter if !code.is_empty() => {
                let typed = code.text().to_string();
                let read = Address::parse(&typed);
                self.sending = true;
                match read.gate.is_some() {
                    true => self.unlock(read),
                    false => self.send(typed),
                }
            }
            _ => {
                code.key(key);
            }
        }
        true
    }

    fn send(&self, code: String) {
        let hub = self.hub.clone();
        let done = self.done.clone();
        tokio::spawn(async move {
            let _ = done.send(pair(&hub, &code).await);
        });
    }

    /// An unlock link where a code was asked for: the hub's address with its gate's secret, which is
    /// all that was missing where this device is still known.
    fn unlock(&mut self, address: Address) {
        self.hub.address = address;
        let hub = self.hub.clone();
        let done = self.done.clone();
        tokio::spawn(async move {
            let _ = done.send(unlocked(&hub).await);
        });
    }

    pub fn poll(&mut self) -> Paired {
        match self.results.try_recv() {
            Ok(Ok(session)) => {
                self.sending = false;
                self.code = None;
                Paired::Ready(session)
            }
            Ok(Err(why)) => {
                self.sending = false;
                if let Some(code) = self.code.as_mut() {
                    code.clear();
                }
                Paired::Failed(why)
            }
            Err(_) => Paired::Waiting,
        }
    }

    pub fn render(&self, buf: &mut Buffer, area: Rect, t: &crate::theme::Theme) {
        let Some(code) = &self.code else { return };
        if area.height == 0 || area.width == 0 {
            return;
        }
        let row = Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        };
        let hub = &self.hub.name;
        let tail = match self.sending {
            true => "  pairing…".to_string(),
            false => "  ↵ pair · esc".to_string(),
        };
        Clear.render(row, buf);
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!(" pair with {hub} "),
                Style::default()
                    .fg(t.on_accent)
                    .bg(t.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" code from `kampr pair` on {hub}, or any signed-in kampr; an unlock link where it is gated: "),
                Style::default().fg(t.dim).bg(t.accent_soft),
            ),
            Span::styled(
                code.marked('▏'),
                Style::default()
                    .fg(t.accent_hi)
                    .bg(t.accent_soft)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(tail, Style::default().fg(t.mute).bg(t.accent_soft)),
        ]))
        .style(Style::default().bg(t.accent_soft))
        .render(row, buf);
    }
}

async fn unlocked(hub: &HubOffer) -> Result<Session, String> {
    let mut config = ClientConfig::load(&hub.config_dir).map_err(|e| e.to_string())?;
    let known = config
        .profiles
        .iter_mut()
        .find(|(_, saved)| saved.origin.trim_end_matches('/') == hub.address.origin);
    let Some((name, profile)) = known else {
        return Err(format!("{} is unlocked · now the pairing code", hub.name));
    };
    profile.gate.clone_from(&hub.address.gate);
    let session = Session::saved(name, profile);
    kampr_client::dial::connect(&session.address(), &session.token, None, DIAL)
        .await
        .map_err(|e| match e {
            DialError::Refused(_) => format!("{} is unlocked · now the pairing code", hub.name),
            e => e.to_string(),
        })?;
    config.save(&hub.config_dir).map_err(|e| e.to_string())?;
    Ok(session)
}

async fn pair(hub: &HubOffer, code: &str) -> Result<Session, String> {
    let paired = kampr_client::pair(&hub.config_dir, &hub.address, code, Some(&hub.name), None)
        .await
        .map_err(|e| e.to_string())?;
    let config = ClientConfig::load(&hub.config_dir).map_err(|e| e.to_string())?;
    let profile = config
        .profiles
        .get(&paired.name)
        .ok_or_else(|| format!("paired, but no profile named {} was saved", paired.name))?;
    Ok(Session::saved(&paired.name, profile))
}
