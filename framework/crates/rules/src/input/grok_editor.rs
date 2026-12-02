use facade_screen::{Screen, VisibleCell};

/// The command palette that opens Grok's external prompt editor without editing the composer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GrokEditorPalette {
    #[default]
    Closed,
    Empty,
    Editor,
    NoEditor,
    Other,
}

impl GrokEditorPalette {
    pub const QUERY: &str = "edit-prompt";

    /// The search field and each choice must be in the same framed palette as the navigation row.
    pub fn read(screen: &Screen) -> Self {
        let view = screen.view();
        let Some((row, left, right)) = view
            .rows
            .iter()
            .enumerate()
            .find_map(|(row, cells)| footer(cells).map(|(left, right)| (row, left, right)))
        else {
            return Self::Closed;
        };
        let mut search = None;
        let mut commands = 0;
        let mut editor = false;
        for row in view.rows[..row].iter().rev() {
            let Some(field) = field(row, left, right) else {
                break;
            };
            let field = field.trim();
            if let Some(query) = field.strip_prefix("search:") {
                search = Some(query.trim().to_owned());
                break;
            }
            if let Some(label) = field.strip_prefix('♦') {
                commands += 1;
                let label = label.trim();
                editor |= label.starts_with("Edit Prompt in External Editor ")
                    && label.ends_with("/edit-prompt");
            }
        }
        match search.as_deref() {
            Some("") => Self::Empty,
            Some(Self::QUERY) if commands == 1 && editor => Self::Editor,
            Some(Self::QUERY) => Self::NoEditor,
            Some(_) => Self::Other,
            None => Self::Closed,
        }
    }
}

fn footer(cells: &[VisibleCell]) -> Option<(usize, usize)> {
    let mut edges = cells.iter().filter(|cell| cell.text() == "│");
    let mut left = edges.next()?;
    for right in edges {
        let Some(label) = field(cells, left.column, right.column) else {
            continue;
        };
        if label
            .split('|')
            .map(str::trim)
            .eq(["↑/↓ nav", "Enter select", "Esc close"])
        {
            return Some((left.column, right.column));
        }
        left = right;
    }
    None
}

fn field(cells: &[VisibleCell], left: usize, right: usize) -> Option<String> {
    let left = cells.binary_search_by_key(&left, |cell| cell.column).ok()?;
    let right = cells
        .binary_search_by_key(&right, |cell| cell.column)
        .ok()?;
    if cells[left].text() != "│" || cells[right].text() != "│" {
        return None;
    }
    Some(
        cells[left + 1..right]
            .iter()
            .map(VisibleCell::text)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_palette_requires_one_visible_editor_action() {
        let screen = |query: &str, choices: &[&str]| {
            let mut screen = Screen::new(120, 24, 0);
            let mut content = format!("  │{:<90}│\r\n", format!("search: {query}"));
            for choice in choices {
                content.push_str(&format!("  │{choice:<90}│\r\n"));
            }
            // The two outer bars can come from the composer behind the palette.
            content.push_str(&format!(
                "│ │{:<90}│ │",
                "   ↑/↓ nav  |  Enter select  |  Esc close"
            ));
            screen.feed(content.as_bytes());
            screen
        };
        let choice = "♦ Edit Prompt in External Editor    /edit-prompt";
        use GrokEditorPalette as Palette;
        assert_eq!(Palette::read(&screen("", &[choice])), Palette::Empty);
        assert_eq!(
            Palette::read(&screen("edit-prompt", &[choice])),
            Palette::Editor
        );
        assert_eq!(
            Palette::read(&screen("edit-promp", &[choice])),
            Palette::Other
        );
        assert_eq!(
            Palette::read(&screen("edit-prompt", &[])),
            Palette::NoEditor
        );
        assert_eq!(
            Palette::read(&screen("edit-prompt", &[choice, choice])),
            Palette::NoEditor
        );
    }
}
