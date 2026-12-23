//! Resolve visual order once per wrapped line. Keep rasterized runs atomic and
//! never send bidi controls or private-use font commands to the client.
use super::Atom;
use forma_model::LayoutDirection;
use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

fn representative(atom: &Atom<'_>) -> char {
    match atom {
        Atom::NativeGlyph { ch, .. } | Atom::BakedGlyph { ch, .. } => *ch,
        Atom::BakedBlock { para, .. } => {
            if para.lines.first().is_some_and(|l| l.rtl) {
                'א'
            } else {
                para.lines
                    .first()
                    .and_then(|line| line.text.chars().next())
                    .unwrap_or('\u{fffc}')
            }
        }
        Atom::Image(..) => '\u{fffc}',
        Atom::Newline => '\n',
    }
}

pub(super) fn breaks(atoms: &[Atom<'_>]) -> Vec<bool> {
    let text: String = atoms.iter().map(representative).collect();
    let mut boundaries = unicode_linebreak::linebreaks(&text)
        .map(|(i, _)| i)
        .peekable();
    let mut clusters = text.grapheme_indices(true).map(|(i, _)| i).peekable();
    let mut before = Vec::with_capacity(atoms.len());
    for (byte, _) in text.char_indices() {
        let cluster = clusters.next_if_eq(&byte).is_some();
        let can_wrap = boundaries.next_if_eq(&byte).is_some();
        before.push(cluster && can_wrap);
    }
    before
}

pub(super) fn order(atoms: &mut [Atom<'_>], direction: Option<LayoutDirection>) -> bool {
    if !direction.is_some_and(LayoutDirection::is_rtl)
        && atoms.iter().all(|a| representative(a).is_ascii())
    {
        return false;
    }
    let mut text = String::new();
    let mut starts = Vec::with_capacity(atoms.len());
    let mut isolate = 0;
    for atom in atoms.iter() {
        let next = match atom {
            Atom::NativeGlyph { .. } => 1,
            Atom::BakedGlyph { .. } => 2,
            _ => 0,
        };
        if isolate != next {
            if isolate != 0 {
                text.push('\u{2069}')
            }
            if next != 0 {
                text.push(if next == 1 { '\u{2068}' } else { '\u{2066}' })
            }
            isolate = next;
        }
        starts.push(text.len());
        text.push(representative(atom));
    }
    if isolate != 0 {
        text.push('\u{2069}')
    }
    // Isolates hide their contents from the paragraph direction algorithm.
    // A native-only label still follows its first strong character.
    let level = direction
        .map(|d| {
            if d.is_rtl() {
                Level::rtl()
            } else {
                Level::ltr()
            }
        })
        .or_else(|| {
            use unicode_bidi::{BidiClass, bidi_class};
            atoms
                .iter()
                .find_map(|atom| match bidi_class(representative(atom)) {
                    BidiClass::L => Some(Level::ltr()),
                    BidiClass::R | BidiClass::AL => Some(Level::rtl()),
                    _ => None,
                })
        });
    let info = BidiInfo::new(&text, level);
    let rtl = info.paragraphs.first().map_or_else(
        || direction.is_some_and(LayoutDirection::is_rtl),
        |p| p.level.is_rtl(),
    );
    if !info.has_rtl() {
        return rtl;
    }
    let mut clusters = vec![];
    let mut levels = vec![];
    for (start, cluster) in text.grapheme_indices(true) {
        let a = starts.partition_point(|i| *i < start);
        let b = starts.partition_point(|i| *i < start + cluster.len());
        if a < b {
            clusters.push(a..b);
            levels.push(info.levels[start])
        }
    }
    let mut destinations = vec![0; atoms.len()];
    for (dest, src) in BidiInfo::reorder_visual(&levels)
        .into_iter()
        .flat_map(|i| clusters[i].clone())
        .enumerate()
    {
        destinations[src] = dest
    }
    for i in 0..atoms.len() {
        while destinations[i] != i {
            let to = destinations[i];
            atoms.swap(i, to);
            destinations.swap(i, to);
        }
    }
    rtl
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich::lines::NativeStyle;

    #[test]
    fn automatic_direction_keeps_native_graphemes_intact() {
        let style = NativeStyle {
            color: 0,
            uniform: false,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
        };
        let mut atoms: Vec<_> = "א\u{05b7}ב"
            .chars()
            .map(|ch| Atom::NativeGlyph {
                ch,
                width: forma_projection::native_metrics::TextAdvance::pixels(1),
                style,
            })
            .collect();
        assert!(order(&mut atoms, None));
        assert_eq!(
            atoms.iter().map(representative).collect::<String>(),
            "בא\u{05b7}"
        );
    }
}
