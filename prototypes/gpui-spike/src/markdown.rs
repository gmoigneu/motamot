//! Presentation-only Markdown parsing. Export and copy retain the original text.
use gpui::{FontStyle, FontWeight, HighlightStyle};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Default, Debug)]
pub struct Block {
    pub text: String,
    pub heading: Option<HeadingLevel>,
    pub list_item: bool,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
}

pub fn parse(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut block = Block::default();
    let mut strong = 0usize;
    let mut emphasis = 0usize;
    let mut item_depth = 0usize;
    let mut lists: Vec<Option<u64>> = Vec::new();
    let flush = |blocks: &mut Vec<Block>, block: &mut Block| {
        if !block.text.is_empty() {
            blocks.push(std::mem::take(block));
        }
    };
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut blocks, &mut block);
                block.heading = Some(level);
            }
            Event::End(TagEnd::Heading(_)) => flush(&mut blocks, &mut block),
            Event::Start(Tag::List(first)) => lists.push(first),
            Event::End(TagEnd::List(_)) => {
                flush(&mut blocks, &mut block);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut blocks, &mut block);
                item_depth += 1;
                block.list_item = true;
                let prefix = match lists.last_mut() {
                    Some(Some(number)) => {
                        let label = format!("{number}.  ");
                        *number += 1;
                        label
                    }
                    _ => "•  ".into(),
                };
                block.text.push_str(&prefix);
            }
            Event::End(TagEnd::Item) => {
                flush(&mut blocks, &mut block);
                item_depth = item_depth.saturating_sub(1);
            }
            Event::End(TagEnd::Paragraph) if item_depth == 0 => flush(&mut blocks, &mut block),
            Event::Start(Tag::Strong) => strong += 1,
            Event::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis += 1,
            Event::End(TagEnd::Emphasis) => emphasis = emphasis.saturating_sub(1),
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                let start = block.text.len();
                block.text.push_str(&text);
                if strong > 0 || emphasis > 0 {
                    block.highlights.push((
                        start..block.text.len(),
                        HighlightStyle {
                            font_weight: (strong > 0).then_some(FontWeight::BOLD),
                            font_style: (emphasis > 0).then_some(FontStyle::Italic),
                            ..Default::default()
                        },
                    ));
                }
            }
            Event::SoftBreak => block.text.push(' '),
            Event::HardBreak => block.text.push('\n'),
            Event::Rule => {
                flush(&mut blocks, &mut block);
                blocks.push(Block {
                    text: "────────".into(),
                    ..Default::default()
                });
            }
            Event::TaskListMarker(done) => block.text.push_str(if done { "☑ " } else { "☐ " }),
            _ => (),
        }
    }
    flush(&mut blocks, &mut block);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unicode_and_formats_emphasis_and_lists() {
        let blocks = parse(
            "# Résumé\n\n- **Décision :** partir *demain*.\n- Autre point\n\n1. Première\n2. Deuxième",
        );
        assert_eq!(
            blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(),
            [
                "Résumé",
                "•  Décision : partir demain.",
                "•  Autre point",
                "1.  Première",
                "2.  Deuxième"
            ]
        );
        assert_eq!(blocks[1].highlights.len(), 2);
        assert!(blocks[1].highlights[0].1.font_weight.is_some());
        assert!(blocks[1].highlights[1].1.font_style.is_some());
    }
    #[test]
    fn unmatched_markers_remain_visible() {
        let blocks = parse("An unmatched ** marker and <b>raw</b>.");
        assert_eq!(blocks[0].text, "An unmatched ** marker and <b>raw</b>.");
    }
}
