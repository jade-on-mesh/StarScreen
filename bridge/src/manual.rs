//! The manual, bundled with the app: docs/MANUAL.md made into one page by tools/build_manual.py.

/// The page. Its pictures are asked for as /manual/<name>.webp.
pub const PAGE: &str = include_str!("../assets/manual/manual.html");

include!("../assets/manual/pictures.rs");

pub fn picture(name: &str) -> Option<&'static [u8]> {
    PICTURES.iter().find(|(n, _)| *n == name).map(|(_, b)| *b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = include_str!("../../docs/MANUAL.md");

    /// (heading, example) for every example in a table's first column.
    fn examples() -> Vec<(&'static str, &'static str)> {
        let (mut out, mut head) = (Vec::new(), None::<&str>);
        for l in TEXT.lines() {
            if !l.starts_with('|') {
                head = None;
                continue;
            }
            let first = l.trim_start_matches('|').split('|').next().unwrap_or("").trim();
            match head {
                None => head = Some(first),
                Some(h) if h == "Say" || h == "Ask your companion" => {
                    if !first.starts_with("---") {
                        out.extend(first.split(" · ").map(|x| (h, x.trim().trim_matches('*'))));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Everything the manual says you can say is understood.
    #[test]
    fn what_the_manual_says_to_say_works() {
        let names: Vec<(i64, String, String)> =
            [(1, "Laranite", "LARA"), (2, "Quantainium", "QUAN"), (3, "Agricium", "AGRI")].iter().map(|(i, n, c)| (*i, n.to_string(), c.to_string())).collect();
        let ex = examples();
        assert!(ex.len() > 250, "only {} examples read", ex.len());
        let companion = |t: &str| {
            crate::services::ask(t).is_some()
                || crate::upgrade::ask(t).is_some()
                || crate::uexask::ask_with(&names, t).is_some()
                || crate::loot::asks(t).is_some()
                || crate::itemfinder::ask(t).is_some()
                || crate::inventory::ask(t).is_some()
                || crate::crew::time_ask(t).is_some()
                || crate::crew::memory_ask(t).is_some()
                || crate::companion::play_ask(t).is_some()
        };
        let bad: Vec<_> = ex
            .iter()
            // (A ship by name needs that ship in your list.)
            .filter(|(_, t)| *t != "where did I park my Zeus")
            .filter(|(h, t)| if *h == "Say" { crate::voice::command_by_text(t, "computer").is_none() } else { !companion(t) })
            .collect();
        assert!(bad.is_empty(), "not understood: {bad:#?}");
    }

    /// Every picture the manual shows is bundled.
    #[test]
    fn its_pictures_are_there() {
        for l in TEXT.lines().filter(|l| l.starts_with("![")) {
            let name = l.rsplit("(manual/").next().unwrap_or("").trim_end_matches(')');
            assert!(picture(name).is_some_and(|b| b.starts_with(b"RIFF")), "{name}");
        }
    }
}
