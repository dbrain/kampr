use crate::layouts::Layout;
use crate::sidebar::{Hosts, Listing};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

/// How many panes a herd remembers having been looked at. Enough for a switcher's empty query to
/// be a useful list, few enough that a pane long gone does not linger in the file.
const RECENT: usize = 20;

/// What this terminal remembers between launches, per device and never on the node: the node's
/// `prefs` follow the operator between machines, and these are about this desk.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Prefs {
    pub list: Listing,
    pub sidebar: Option<u16>,
    /// Most recent first, keyed by the herd's origin: a pane id means nothing on another herd.
    pub recent: BTreeMap<String, Vec<String>>,
    /// docs/30's standing filters, as their terms read: hidden on this desk until taken off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<String>,
    /// The focus held on each herd, by its origin, until it is cleared.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub focus: BTreeMap<String, Vec<String>>,
    /// A name of [`crate::theme::THEMES`].
    pub theme: Option<String>,
    /// Whether that theme's own colours are a pane's sixteen slots too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skin: bool,
    pub hosts: Hosts,
    /// The mosaics kept by name on each herd, and the one each was left showing.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<String, Vec<Layout>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mosaic: BTreeMap<String, Layout>,
    #[serde(skip_serializing_if = "is_default")]
    pub files: crate::files::Ways,
    #[serde(skip_serializing_if = "is_default")]
    pub away: crate::away::Seen,
    /// When each session was looked at here, by the herd's origin, where its hub does not keep it
    /// (docs/36 §3).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub visited: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rests: BTreeMap<String, Vec<(i64, i64)>>,
    /// The operator's own tables, read as they stand and never written: `save` leaves them, and
    /// anything else in the file that is not kampr's, exactly as they are.
    #[serde(skip)]
    pub toast: Option<crate::alert::Setting>,
    #[serde(skip)]
    pub keys: Option<toml::Value>,
    /// `output_search = false` keeps the goto box from asking nodes what their sessions printed.
    #[serde(skip)]
    pub output_search: Option<bool>,
    /// `search_everywhere = true` opens the goto box searching conversations and files as well.
    #[serde(skip)]
    pub search_everywhere: Option<bool>,
    /// `clipboard = false` leaves this terminal's clipboard alone when a program in a pane copies.
    #[serde(skip)]
    pub clipboard: Option<bool>,
    /// What in the file could not be read, each in a sentence.
    #[serde(skip)]
    pub problems: Vec<String>,
    /// The fields those are about, which this launch does not know and so never writes.
    #[serde(skip)]
    unread: Vec<&'static str>,
    /// Each of kampr's own fields as this launch last read or wrote it. Only what moved since is
    /// written, so two clients open at once do not undo each other.
    #[serde(skip)]
    settled: toml::Table,
}

const OWN: [&str; 14] = [
    "list", "sidebar", "recent", "hosts", "filters", "focus", "theme", "skin", "layouts", "mosaic", "files",
    "away", "visited", "rests",
];

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Prefs {
    pub fn path(config_dir: &Path) -> PathBuf {
        config_dir.join("tui.toml")
    }

    /// A missing file is a first launch, and one that cannot be read is not a reason to refuse to
    /// open.
    pub fn load(config_dir: &Path) -> Self {
        let text = match std::fs::read_to_string(Self::path(config_dir)) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Self::default(),
            Err(e) => return Self::unreadable(format!("not read, and left as it is · {e}")),
        };
        let mut table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(e) => return Self::unreadable(not_toml(&text, &e)),
        };
        let mut prefs = Self::default();
        prefs.list = prefs.field(&mut table, "list").unwrap_or_default();
        prefs.sidebar = prefs.field(&mut table, "sidebar");
        prefs.recent = prefs.field(&mut table, "recent").unwrap_or_default();
        prefs.hosts = prefs.field(&mut table, "hosts").unwrap_or_default();
        prefs.filters = prefs.field(&mut table, "filters").unwrap_or_default();
        prefs.focus = prefs.field(&mut table, "focus").unwrap_or_default();
        prefs.theme = prefs.field(&mut table, "theme");
        prefs.skin = prefs.field(&mut table, "skin").unwrap_or_default();
        prefs.layouts = prefs.field(&mut table, "layouts").unwrap_or_default();
        prefs.mosaic = prefs.field(&mut table, "mosaic").unwrap_or_default();
        prefs.files = prefs.field(&mut table, "files").unwrap_or_default();
        prefs.away = prefs.field(&mut table, "away").unwrap_or_default();
        prefs.visited = prefs.field(&mut table, "visited").unwrap_or_default();
        prefs.rests = prefs.field(&mut table, "rests").unwrap_or_default();
        prefs.toast = prefs.field(&mut table, "toast");
        prefs.output_search = prefs.field(&mut table, "output_search");
        prefs.search_everywhere = prefs.field(&mut table, "search_everywhere");
        prefs.clipboard = prefs.field(&mut table, "clipboard");
        prefs.keys = table.remove("keys");
        prefs.settled = toml::Table::try_from(&prefs).unwrap_or_default();
        prefs
    }

    fn unreadable(why: String) -> Self {
        Self {
            problems: vec![why],
            unread: OWN.to_vec(),
            ..Self::default()
        }
    }

    fn field<T: DeserializeOwned>(&mut self, table: &mut toml::Table, name: &'static str) -> Option<T> {
        match table.remove(name)?.try_into() {
            Ok(value) => Some(value),
            Err(e) => {
                self.problems.push(format!("{name}: {}", first_line(e.message())));
                self.unread.push(name);
                None
            }
        }
    }

    pub fn save(&mut self, config_dir: &Path) -> std::io::Result<()> {
        let now = toml::Table::try_from(&*self).map_err(std::io::Error::other)?;
        let moved: Vec<&str> = OWN
            .into_iter()
            .filter(|key| !self.unread.contains(key) && self.settled.get(*key) != now.get(*key))
            .collect();
        if moved.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(config_dir)?;
        let path = Self::path(config_dir);
        let mut file: DocumentMut = match std::fs::read_to_string(&path) {
            Ok(text) => text.parse().map_err(|e| {
                std::io::Error::other(format!(
                    "{} is not TOML, so it is left alone: {e}",
                    path.display()
                ))
            })?,
            Err(e) if e.kind() == ErrorKind::NotFound => DocumentMut::new(),
            Err(e) => return Err(e),
        };
        let mut mine: DocumentMut = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)?
            .parse()
            .map_err(std::io::Error::other)?;
        for key in moved {
            match mine.remove(key) {
                Some(item) => file.insert(key, item),
                None => file.remove(key),
            };
        }
        crate::replace::whole(&path, &file.to_string())?;
        self.settled = now;
        Ok(())
    }

    /// The layouts as another client open on this desk may have left them since.
    pub fn reread_layouts(&mut self, config_dir: &Path) {
        let mut now = Self::load(config_dir);
        if self.unread.contains(&"layouts") || !now.unread.is_empty() {
            return;
        }
        self.layouts = now.layouts;
        match now.settled.remove("layouts") {
            Some(settled) => self.settled.insert("layouts".into(), settled),
            None => self.settled.remove("layouts"),
        };
    }

    pub fn recent(&self, origin: &str) -> &[String] {
        self.recent.get(origin).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether anything moved, so a refocus on the pane already first writes nothing.
    pub fn viewed(&mut self, origin: &str, pane: &str) -> bool {
        let list = self.recent.entry(origin.to_string()).or_default();
        if list.first().is_some_and(|first| first == pane) {
            return false;
        }
        list.retain(|seen| seen != pane);
        list.insert(0, pane.to_string());
        list.truncate(RECENT);
        true
    }
}

fn not_toml(text: &str, e: &toml::de::Error) -> String {
    let at = e.span().map_or(0, |span| span.start.min(text.len()));
    let line = text.as_bytes()[..at].iter().filter(|b| **b == b'\n').count() + 1;
    format!(
        "line {line} is not TOML, so none of it is read and it is left as it is · {}",
        first_line(e.message())
    )
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}
