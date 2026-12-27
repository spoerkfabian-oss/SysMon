//! The handbook: a small book about SysMon and what its values mean. The text is in `handbook.md`.

use std::sync::OnceLock;

use crate::state::Page;

/// The name of a chapter in the file.
pub(crate) type Key = &'static str;

/// One chapter.
#[derive(Debug)]
pub(crate) struct Chapter {
    pub(crate) key: Key,
    pub(crate) title: &'static str,
    pub(crate) blocks: Vec<Block>,
}

/// A piece of a chapter. `**` stands around words that are written on the screen.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Heading(&'static str),
    Text(&'static str),
    Point(&'static str),
    Step(&'static str, &'static str),
    Picture(Picture),
}

/// A drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Picture {
    Window,
    Treemap,
    Graph,
    Memory,
    Temperature,
}

impl Chapter {
    /// Whether all words of the search are in it.
    pub(crate) fn contains(&self, search: &str) -> bool {
        let texts = self.blocks.iter().filter_map(|block| match block {
            Block::Heading(text) | Block::Text(text) | Block::Point(text) => Some(*text),
            Block::Step(_, text) => Some(*text),
            Block::Picture(_) => None,
        });
        let texts: Vec<_> = texts.chain([self.title]).map(str::to_lowercase).collect();
        let found = |word: &str| texts.iter().any(|text| text.contains(word));
        search.to_lowercase().split_whitespace().all(found)
    }
}

/// All chapters in the order of the book.
pub(crate) fn chapters() -> &'static [Chapter] {
    static CHAPTERS: OnceLock<Vec<Chapter>> = OnceLock::new();
    CHAPTERS.get_or_init(|| parse(include_str!("handbook.md")))
}

/// The chapter about a page of the hardware tab.
pub(crate) fn about(page: &Page) -> Key {
    match page {
        Page::Overview => "hardware",
        Page::Cpu => "cpu",
        Page::Memory => "memory",
        Page::Disk(_) => "disk",
        Page::Network(_) => "network",
        Page::Gpu(_) => "gpu",
        Page::Battery(_) => "battery",
        Page::Sensors => "heat",
    }
}

fn parse(text: &'static str) -> Vec<Chapter> {
    let mut chapters: Vec<Chapter> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(line) = line.strip_prefix("# ") {
            let (key, title) = line.split_once(": ").unwrap_or((line, line));
            chapters.push(Chapter {
                key,
                title,
                blocks: Vec::new(),
            });
        } else if let Some(chapter) = chapters.last_mut() {
            chapter.blocks.push(block(line));
        }
    }
    chapters
}

fn block(line: &'static str) -> Block {
    let picture = match line {
        "![window]" => Some(Picture::Window),
        "![treemap]" => Some(Picture::Treemap),
        "![graph]" => Some(Picture::Graph),
        "![memory]" => Some(Picture::Memory),
        "![temperature]" => Some(Picture::Temperature),
        _ => None,
    };
    if let Some(picture) = picture {
        return Block::Picture(picture);
    }
    if let Some(text) = line.strip_prefix("## ") {
        return Block::Heading(text);
    }
    if let Some(text) = line.strip_prefix("- ") {
        return Block::Point(text);
    }
    match line.split_once(". ") {
        Some((number, text)) if number.parse::<u32>().is_ok() => Block::Step(number, text),
        _ => Block::Text(line),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_book_is_complete_and_well_written() {
        let chapters = chapters();
        let keys: HashSet<_> = chapters.iter().map(|chapter| chapter.key).collect();
        assert_eq!(keys.len(), chapters.len(), "no key twice");
        for page in [
            Page::Overview,
            Page::Cpu,
            Page::Memory,
            Page::Disk(String::new()),
            Page::Network(String::new()),
            Page::Gpu(sysmon_sensors::GpuId::default()),
            Page::Battery(String::new()),
            Page::Sensors,
        ] {
            assert!(keys.contains(about(&page)), "{page:?}");
        }
        for chapter in chapters {
            assert!(!chapter.blocks.is_empty(), "{}", chapter.key);
            for block in &chapter.blocks {
                if let Block::Text(text) | Block::Point(text) | Block::Step(_, text) = block {
                    assert!(!text.starts_with("!["), "unknown picture: {text}");
                    assert_eq!(text.matches("**").count() % 2, 0, "{text}");
                }
            }
        }
    }

    #[test]
    fn lines_become_blocks() {
        let text =
            "lost\n# a: One\nText 1.5 long\n\n## Part\n- point\n12. step\n![graph]\n# b: Two";
        let chapters = parse(text);
        assert_eq!((chapters[0].key, chapters[0].title), ("a", "One"));
        let expected = [
            Block::Text("Text 1.5 long"),
            Block::Heading("Part"),
            Block::Point("point"),
            Block::Step("12", "step"),
            Block::Picture(Picture::Graph),
        ];
        assert_eq!(chapters[0].blocks, expected);
        assert_eq!(chapters.len(), 2);
    }

    #[test]
    fn a_search_needs_all_words() {
        let chapters = parse("# a: One\nThe **Swap** file\n- is slow");
        assert!(chapters[0].contains("SWAP slow"));
        assert!(chapters[0].contains("one"));
        assert!(!chapters[0].contains("swap fast"));
        assert!(chapters[0].contains("  "));
    }
}
