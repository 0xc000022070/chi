use maud::{Markup, html};

use crate::{linear::days_from_civil, plans::Plan};

fn day(date: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| date.get(range)?.parse::<i64>().ok();
    Some(days_from_civil(number(0..4)?, number(5..7)?, number(8..10)?))
}

fn span(plan: &Plan) -> Option<(i64, i64)> {
    let start = day(&plan.start_date).or_else(|| day(&plan.target_date))?;
    Some((start, day(&plan.target_date).unwrap_or(start).max(start)))
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn months(first: i64, last: i64, from: &str) -> Vec<(String, i64)> {
    let (mut year, mut month) = (from.get(0..4).and_then(|y| y.parse().ok()).unwrap_or(1970), from.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1));
    let mut ticks = Vec::new();
    loop {
        let at = days_from_civil(year, month, 1);
        if at > last {
            return ticks;
        }
        if at >= first {
            ticks.push((format!("{} {year}", MONTHS[(month - 1) as usize]), at));
        }
        (year, month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    }
}

pub fn timeline(plans: &[&Plan], today: &str) -> Markup {
    let dated: Vec<(&Plan, i64, i64)> = plans.iter().filter_map(|plan| span(plan).map(|(start, end)| (*plan, start, end))).collect();
    let now = day(today).unwrap_or_default();
    let first = dated.iter().map(|d| d.1).chain([now]).min().unwrap_or(now) - 30;
    let last = dated.iter().map(|d| d.2).chain([now]).max().unwrap_or(now) + 60;
    let from = dated.iter().map(|d| d.0).filter_map(|plan| [&plan.start_date, &plan.target_date].into_iter().find(|d| !d.is_empty())).chain([&today.to_owned()]).min().cloned().unwrap_or_default();
    let percent = |at: i64| format!("{:.2}%", (at - first) as f64 * 100.0 / (last - first) as f64);
    html! {
        div.timeline style={ "--today:" (percent(now)) } {
            div.tl-lane { span {} div.tl-track.tl-months { @for (label, at) in months(first - 31, last, &from) { @if at >= first { span style={ "left:" (percent(at)) } { (label) } } } } }
            @for (plan, start, end) in &dated {
                div.tl-lane {
                    a href={ "plans/" (plan.id) } { (plan.name) }
                    div.tl-track {
                        a class={ "tl-bar " (plan.health) } href={ "plans/" (plan.id) } title={ (plan.start_date) " → " (plan.target_date) " " (plan.health.replace('_', " ")) }
                            style={ "left:" (percent(*start)) ";width:max(6px," (percent(end + 1 - start + first)) ")" } { (plan.progress()) "%" }
                    }
                }
            }
            @let undated: Vec<&&Plan> = plans.iter().filter(|plan| span(plan).is_none()).collect();
            @if !undated.is_empty() {
                p.dim { "Set a start or target date to place these on the timeline: " @for (i, plan) in undated.iter().enumerate() { @if i > 0 { ", " } a href={ "plans/" (plan.id) } { (plan.name) } } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_tick_on_the_first_inside_the_range() {
        let (first, last) = (day("2026-01-20").unwrap(), day("2026-03-05").unwrap());
        let ticks = months(first, last, "2026-01-20");
        assert_eq!(ticks.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Feb 2026", "Mar 2026"]);
        assert_eq!(ticks[0].1, day("2026-02-01").unwrap());
    }
}
