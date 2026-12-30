//! "Brief me": what a pilot wants to know on sitting down, in one answer. Where the ship is, the
//! contracts that are open, tonight's plan, an event that's on, and the radio. What there's nothing
//! to say about is left out.

use std::path::Path;

/// The parts, already in words (empty: left out).
#[derive(Default)]
pub struct Parts {
    pub ship: String,
    pub contracts: Vec<String>,
    /// What to do next for the one being tracked.
    pub objective: String,
    pub plan: String,
    pub event: String,
    pub radio: String,
}

pub fn answer(dir: &Path, contracts: Vec<String>, objective: String) -> String {
    let now = chrono::Utc::now().timestamp_millis();
    let hour = chrono::Timelike::hour(&chrono::Local::now());
    say(hour, &Parts {
        ship: if crate::parked::rows().is_empty() { String::new() } else { crate::parked::answer(dir, crate::parked::Ask::Where(""), now) },
        contracts,
        objective,
        plan: if crate::plan::now(dir).0.stops.is_empty() { String::new() } else { crate::tonight::answer(dir, crate::tonight::Ask::Next, None) },
        event: crate::events::on_now(),
        radio: crate::stations::briefly(),
    })
}

fn say(hour: u32, p: &Parts) -> String {
    let mut v = vec![match hour { 5..=11 => "Good morning.", 12..=17 => "Good afternoon.", _ => "Good evening." }.to_owned()];
    let n = v.len();
    if !p.ship.is_empty() {
        v.push(p.ship.clone());
    }
    match p.contracts.as_slice() {
        [] => {}
        [one] => v.push(format!("One contract is open: {}.", tidy(one))),
        all => {
            let named: Vec<&str> = all.iter().take(3).map(|t| tidy(t)).collect();
            let more = if all.len() > 3 { format!(", and {} more", all.len() - 3) } else { String::new() };
            v.push(format!("{} contracts are open: {}{more}.", all.len(), named.join("; ")));
        }
    }
    if !p.contracts.is_empty() && !p.objective.is_empty() {
        v.push(format!("The one you're tracking says: {}.", tidy(&p.objective)));
    }
    if !p.plan.is_empty() {
        v.push(format!("On tonight's plan: {}", p.plan));
    }
    if v.len() == n {
        v.push("Nothing is open: no contracts, and nothing on tonight's plan.".into());
    }
    for t in [&p.event, &p.radio] {
        if !t.is_empty() {
            v.push(t.clone());
        }
    }
    v.join(" ")
}

fn tidy(t: &str) -> &str {
    t.trim().trim_end_matches(['.', ':'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_there_is_and_nothing_else() {
        assert_eq!(say(20, &Parts::default()), "Good evening. Nothing is open: no contracts, and nothing on tonight's plan.");
        let p = Parts {
            ship: "You left your Zeus at Levski, 2 hours ago.".into(),
            contracts: ["Haul: small", "Bounty.", "Mine", "Salvage"].map(String::from).to_vec(),
            objective: "Go to Levski.".into(),
            plan: "Next stop, Area18.".into(),
            event: "Luminalia is on until January 11.".into(),
            radio: String::new(),
        };
        assert_eq!(say(9, &p), "Good morning. You left your Zeus at Levski, 2 hours ago. 4 contracts are open: Haul: small; Bounty; Mine, and 1 more. The one you're tracking says: Go to Levski. On tonight's plan: Next stop, Area18. Luminalia is on until January 11.");
        assert!(say(13, &Parts { contracts: vec!["Haul".into()], ..Default::default() }).ends_with("One contract is open: Haul."));
    }
}
