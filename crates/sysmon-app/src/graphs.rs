//! Which graphs the user has hidden.

use serde_json::Value;

use crate::state::Page;

/// The graphs that can be hidden, by the names of their pages. The biggest one of a part always stays.
const ALL: [(&str, &str); 39] = [
    ("Overview", "CPU, every core"),
    ("Overview", "Memory and swap"),
    ("Overview", "Network"),
    ("Overview", "Disks"),
    ("Overview", "GPU"),
    ("Overview", "Temperatures"),
    ("CPU", "Speed"),
    ("CPU", "Temperature"),
    ("CPU", "Speed of every core"),
    ("CPU", "All temperatures"),
    ("CPU", "Power"),
    ("CPU", "Fans"),
    ("CPU", "Utilization of every core"),
    ("Memory", "Swap usage"),
    ("Memory", "Swap traffic"),
    ("Memory", "Cached files"),
    ("Memory", "Free"),
    ("Memory", "Reserved"),
    ("Memory", "System"),
    ("Memory", "Shared"),
    ("Memory", "Not written yet"),
    ("Memory", "Programs wait for memory"),
    ("Disk", "Transfer rate"),
    ("Disk", "Temperature"),
    ("Disk", "Read"),
    ("Disk", "Write"),
    ("Disk", "Answer time"),
    ("Disk", "Accesses per second"),
    ("Network", "Receive"),
    ("Network", "Send"),
    ("GPU", "Speed"),
    ("GPU", "Watching and recording video"),
    ("GPU", "Memory"),
    ("GPU", "Temperature"),
    ("GPU", "Power"),
    ("GPU", "Fan"),
    ("Sensors", "Temperatures"),
    ("Sensors", "Fans"),
    ("Sensors", "Power"),
];

/// One bit for each graph in `ALL`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HiddenGraphs(u64);

fn page_name(page: &Page) -> &'static str {
    match page {
        Page::Overview => "Overview",
        Page::Cpu => "CPU",
        Page::Memory => "Memory",
        Page::Disk(_) => "Disk",
        Page::Network(_) => "Network",
        Page::Gpu(_) => "GPU",
        // Has too few to choose from.
        Page::Battery(_) => "Battery",
        Page::Sensors => "Sensors",
    }
}

/// The names of the graphs on this page that can be hidden.
pub(crate) fn names(page: &Page) -> impl Iterator<Item = &'static str> {
    let page = page_name(page);
    let own = ALL.iter().filter(move |(other, _)| *other == page);
    own.map(|(_, name)| *name)
}

impl HiddenGraphs {
    fn bit(page: &str, name: &str) -> u64 {
        let place = ALL.iter().position(|graph| *graph == (page, name));
        place.map_or(0, |place| 1 << place)
    }

    pub(crate) fn shows(self, page: &Page, name: &str) -> bool {
        self.0 & Self::bit(page_name(page), name) == 0
    }

    /// The same with this graph shown or hidden.
    pub(crate) fn with(self, page: &Page, name: &str, shown: bool) -> Self {
        let bit = Self::bit(page_name(page), name);
        Self(if shown { self.0 & !bit } else { self.0 | bit })
    }

    /// For the file.
    pub(crate) fn texts(self) -> Vec<String> {
        let places = ALL.iter().enumerate();
        let hidden = places.filter(|(place, _)| self.0 & (1 << place) != 0);
        hidden
            .map(|(_, (page, name))| format!("{page}: {name}"))
            .collect()
    }

    /// Unknown ones, for example of a newer version, are skipped.
    pub(crate) fn read(texts: &Value) -> Self {
        let texts = texts.as_array().into_iter().flatten();
        let pairs = texts.filter_map(|text| text.as_str()?.split_once(": "));
        Self(pairs.fold(0, |all, (page, name)| all | Self::bit(page, name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphs_are_hidden_on_their_page_only() {
        let hidden = HiddenGraphs::default().with(&Page::Cpu, "Power", false);
        assert!(!hidden.shows(&Page::Cpu, "Power"));
        assert!(hidden.shows(&Page::Sensors, "Power"));
        assert_eq!(hidden.with(&Page::Cpu, "Power", true), Default::default());
        let last = hidden.with(&Page::Sensors, "Power", false);
        assert_eq!(last.texts(), ["CPU: Power", "Sensors: Power"]);
        assert_eq!(HiddenGraphs::read(&last.texts().into()), last);
        let unknown = serde_json::json!(["CPU: Magic", 7, "x"]);
        assert_eq!(HiddenGraphs::read(&unknown), HiddenGraphs::default());
    }
}
