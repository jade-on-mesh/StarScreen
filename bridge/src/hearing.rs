//! Names the way they were meant. Speech recognition has never heard of the RSI Zeus: it writes "RS
//! Izus", and the archive has nothing on that. Before she looks something up, words the archive
//! doesn't know are held against every name it does (ships, places, people, companies, factions) by
//! how they sound and are spelled, and the nearest name takes their place when it's near enough.

use std::collections::HashSet;

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().replace('\u{2019}', "'").chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect::<String>().split_whitespace().map(|w| w.trim_matches('\'').trim_end_matches("'s").replace('\'', "")).filter(|w| !w.is_empty()).collect()
}

/// How it sounds, roughly, as one run of letters: "knox", "nocks" and "nox" come out the same.
pub fn sound(w: &str) -> String {
    let w = w.strip_prefix("kn").map_or_else(|| w.to_owned(), |r| format!("n{r}"));
    let w = w.replace("ck", "k").replace("ph", "f").replace("qu", "k").replace('q', "k").replace('x', "ks").replace("ce", "se").replace("ci", "si").replace('c', "k").replace('z', "s").replace('y', "i");
    let mut out = String::new();
    for c in w.chars() {
        if !out.ends_with(c) || c.is_ascii_digit() {
            out.push(c);
        }
    }
    out
}

/// Its consonants only: vowels are what's misheard most.
fn bones(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if (i == 0 || !"aeiouh".contains(c)) && !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// Letters to change to get from one to the other.
fn far(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut diag = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let up = row[j];
            row[j] = (diag + usize::from(a[i - 1] != b[j - 1])).min(up + 1).min(row[j - 1] + 1);
            diag = up;
        }
    }
    row[b.len()]
}
pub fn like(a: &str, b: &str) -> f32 {
    let n = a.chars().count().max(b.chars().count());
    if n == 0 { 0.0 } else { 1.0 - far(a, b) as f32 / n as f32 }
}

struct Name {
    text: String,
    joined: String,
    sound: String,
    bones: String,
}

pub struct Names {
    list: Vec<Name>,
    known: HashSet<String>,
}

const COMMON: &[&str] = &["tell", "me", "about", "what", "whats", "who", "whos", "how", "why", "when", "where", "which", "history", "story", "please", "okay", "hey", "nova", "computer", "explain", "describe", "know", "anything", "something", "everything", "ship", "ships", "company", "called", "named", "find", "information", "info", "favorite", "favourite", "hello", "thanks", "yeah", "gonna", "wanna", "dont", "cant", "wont", "didnt", "isnt", "doesnt", "youre", "im", "ive", "id", "ill", "youve", "lets", "thats", "theres"];

impl Names {
    /// `names`: what things are called; `prose`: text whose words are ordinary ones.
    pub fn new<'a>(names: impl Iterator<Item = &'a str>, prose: &str) -> Names {
        let mut known: HashSet<String> = words(prose).into_iter().collect();
        known.extend(COMMON.iter().map(|w| w.to_string()));
        let mut seen = HashSet::new();
        let mut list = Vec::new();
        for n in names {
            // "Crusader (Stanton II)": the name, and the one in brackets.
            for part in n.split(['(', ')']).map(str::trim).filter(|p| p.chars().any(char::is_alphabetic)) {
                let w = words(part);
                known.extend(w.iter().cloned());
                let joined = w.concat();
                if w.len() > 5 || joined.len() < 4 || !seen.insert(joined.clone()) {
                    continue;
                }
                let s = sound(&joined);
                list.push(Name { text: part.to_owned(), bones: bones(&s), sound: s, joined });
            }
        }
        Names { list, known }
    }

    /// The question with its misheard names put right, if there were any.
    pub fn put_right(&self, question: &str) -> Option<String> {
        // Each word with where it stands in the question.
        let mut toks: Vec<(usize, usize, String)> = Vec::new();
        for (a, w) in question.split_whitespace().map(|w| (w.as_ptr() as usize - question.as_ptr() as usize, w)) {
            let w2 = w.trim_matches(|c: char| !c.is_alphanumeric());
            if w2.is_empty() {
                continue;
            }
            let a = a + w.find(w2).unwrap_or(0);
            let b = a + w2.len();
            // (A possessive stays on: "Zeus's".)
            let b = if question[a..b].ends_with("'s") { b - 2 } else { b };
            toks.push((a, b, words(&question[a..b]).concat()));
        }
        let strange = |w: &str| !w.chars().all(|c| c.is_ascii_digit()) && !self.known.contains(w) && !self.known.contains(w.trim_end_matches('s'));
        let mut best: Option<(f32, usize, usize, &str)> = None;
        for i in 0..toks.len() {
            for n in 1..=4.min(toks.len() - i) {
                let span = &toks[i..i + n];
                // Ordinary words round a name aren't part of it.
                let edge = |w: &str| COMMON.contains(&w) || ["the", "a", "an", "of", "is", "was", "in", "on", "to", "and", "for", "did", "do", "does", "are", "it", "you", "i", "s"].contains(&w);
                if edge(&span[0].2) || edge(&span[n - 1].2) {
                    continue;
                }
                let odd = span.iter().any(|t| strange(&t.2));
                let joined: String = span.iter().map(|t| t.2.as_str()).collect();
                if joined.len() < 4 {
                    continue;
                }
                let s = sound(&joined);
                let b = bones(&s);
                for name in &self.list {
                    let score = if name.joined == joined {
                        // Said right already, or only run together or apart ("arc corp").
                        if n == words(&name.text).len() { continue }
                        1.1
                    } else if name.sound.len().abs_diff(s.len()) > 3 {
                        continue;
                    } else if !odd {
                        // All ordinary words: only when they sound the same ("nine tales").
                        if n < 2 || b != name.bones || s.len() < 7 || like(&s, &name.sound) < 0.75 { continue }
                        0.9
                    } else {
                        let (a, c) = (like(&s, &name.sound), like(&b, &name.bones));
                        if a < 0.6 || s.len().min(name.sound.len()) < 4 { continue }
                        // Short words are alike by chance.
                        (a + c) / 2.0 - if s.len() < 6 && a < 1.0 { 0.06 } else { 0.0 }
                    };
                    // Of two as near, the one that explains more of what was said.
                    let rank = score + 0.02 * n as f32;
                    if score >= (if s.len() >= 8 { 0.8 } else { 0.82 }) && best.is_none_or(|x| rank > x.0) {
                        best = Some((rank, span[0].0, span[n - 1].1, &name.text));
                    }
                }
            }
        }
        let (_, a, b, name) = best?;
        Some(format!("{}{name}{}", &question[..a], &question[b..]))
    }
}

/// A question with its names put right, by everything the archive has a name for. The list is made
/// once, when the Galactapedia's titles are in.
pub fn put_right(question: &str) -> Option<String> {
    static NAMES: std::sync::Mutex<Option<(usize, std::sync::Arc<Names>)>> = std::sync::Mutex::new(None);
    let titles = crate::lore::titles();
    let names = {
        let mut g = NAMES.lock().expect("names");
        match g.as_ref().filter(|(n, _)| *n == titles.len()) {
            Some((_, l)) => l.clone(),
            None => {
                let (own, prose) = crate::lorebook::names_and_prose();
                let l = std::sync::Arc::new(Names::new(titles.iter().map(String::as_str).chain(own.iter().map(String::as_str)), prose));
                *g = Some((titles.len(), l.clone()));
                l
            }
        }
    };
    names.put_right(question)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(titles: &[String]) -> Names {
        let (own, prose) = crate::lorebook::names_and_prose();
        Names::new(titles.iter().map(String::as_str).chain(own.iter().map(String::as_str)), prose)
    }

    #[test]
    fn misheard_names_are_put_right() {
        let titles: Vec<String> = ["Zeus", "Hurston (Stanton I)", "ArcCorp (Stanton III)", "microTech (Stanton IV)", "Vanduul", "Tevarin", "Drake Interplanetary", "Carrack", "Caterpillar", "Nine Tails", "Xi'an", "Pyro System", "Levski", "Aegis Dynamics"].iter().map(|s| s.to_string()).collect();
        let n = names(&titles);
        let right = |q: &str| n.put_right(q).unwrap_or_else(|| q.to_owned());
        // What she heard on 27 December 2026.
        assert_eq!(right("Tell me the history of the RS Izus."), "Tell me the history of the RSI Zeus.");
        assert_eq!(right("What do you know about Hersten?"), "What do you know about Hurston?");
        assert_eq!(right("Who are the Van Dool?"), "Who are the Vanduul?");
        assert_eq!(right("who are the nine tales"), "who are the Nine Tails");
        assert_eq!(right("Tell me about the Kata Pillar"), "Tell me about the Caterpillar");
        assert_eq!(right("Tell me about arc corp"), "Tell me about ArcCorp");
        assert_eq!(right("tell me about the Karrak"), "tell me about the Carrack");
        // Nothing to put right: said as it was.
        for q in ["Tell me about the history of the RSI Zeus", "What's your favourite food?", "How are you feeling today?", "Who built the Carrack?", "Do you think we should buy a bigger ship?", "Tell me a joke about pizza", "What should I name my dog?", "What is the weather like on Hurston?"] {
            assert_eq!(n.put_right(q), None, "{q}");
        }
    }

    /// Against the real Galactapedia index: HEARING_INDEX=<index.json> cargo test -- --ignored hearing
    #[test]
    #[ignore]
    fn on_the_real_index() {
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(std::env::var("HEARING_INDEX").unwrap()).unwrap()).unwrap();
        let t: Vec<String> = j["items"].as_array().unwrap().iter().map(|e| e["title"].as_str().unwrap().to_owned()).collect();
        let n = names(&t);
        for q in std::fs::read_to_string(std::env::var("HEARING_ASK").unwrap()).unwrap().lines() {
            println!("{q}  =>  {}", n.put_right(q).unwrap_or_else(|| "(same)".into()));
        }
    }
}
