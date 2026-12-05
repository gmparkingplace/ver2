use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Args {
    pub url: String,
    pub tab: Option<String>,
    pub action: String,
    pub subaction: Option<String>,
    pub values: BTreeMap<String, String>,
}
impl Args {
    pub fn value(&self, k: &str) -> Option<&str> {
        self.values.get(k).map(String::as_str)
    }
}
#[derive(Debug)]
pub enum Parsed {
    Run(Args),
    Help(String),
    Error(String),
}
fn help_for(context: &str) -> &'static str {
    match context {
        "tabs" => include_str!("../fixtures/help/tabs.txt"),
        "inspect" => include_str!("../fixtures/help/inspect.txt"),
        "result" => include_str!("../fixtures/help/result.txt"),
        "view" => include_str!("../fixtures/help/view.txt"),
        "auto" => include_str!("../fixtures/help/auto.txt"),
        "vp" => include_str!("../fixtures/help/vp.txt"),
        "patterns" => include_str!("../fixtures/help/patterns.txt"),
        "events" => include_str!("../fixtures/help/events.txt"),
        "events list" => include_str!("../fixtures/help/events-list.txt"),
        "events show" => include_str!("../fixtures/help/events-show.txt"),
        "low" => include_str!("../fixtures/help/low.txt"),
        "monitor" => include_str!("../fixtures/help/monitor.txt"),
        "monitor status" => include_str!("../fixtures/help/monitor-status.txt"),
        "monitor start" => include_str!("../fixtures/help/monitor-start.txt"),
        "monitor pause" => include_str!("../fixtures/help/monitor-pause.txt"),
        _ => include_str!("../fixtures/help/root.txt"),
    }
}
fn usage(context: &str) -> String {
    help_for(context)
        .split("\n\n")
        .next()
        .unwrap_or("")
        .to_string()
}
fn error(context: &str, message: &str) -> Parsed {
    Parsed::Error(format!(
        "{}\nchartctl{}: error: {message}\n",
        usage(context),
        if context.is_empty() {
            String::new()
        } else {
            format!(" {context}")
        }
    ))
}
fn specs(context: &str) -> Vec<&'static str> {
    match context {
        "" => vec!["url", "tab"],
        "view" => vec!["symbol", "tf", "period", "as-of"],
        "vp" => vec!["symbol", "as-of"],
        "patterns" => vec!["symbol", "tf", "kind"],
        "events list" => vec!["symbol", "cursor", "tf"],
        "events show" => vec!["id"],
        "low" => vec![
            "symbol", "tf", "as-of", "input", "cache", "project", "max-atr", "strategy",
        ],
        _ => vec![],
    }
}
fn choices(context: &str, key: &str) -> Option<&'static [&'static str]> {
    match (context, key) {
        ("view", "tf") => Some(&["D", "W", "H4", "M"]),
        ("patterns", "tf") => Some(&["D", "W", "M", "H4"]),
        ("low" | "events list", "tf") => Some(&["D", "H4"]),
        ("view", "period") => Some(&["1M", "3M", "6M", "1Y", "ALL"]),
        ("patterns", "kind") => Some(&["horizontal", "flag", "triangle"]),
        ("low", "strategy") => Some(&["R", "H", "both"]),
        _ => None,
    }
}
fn list_choices(a: &[&str]) -> String {
    a.join(", ")
}
pub fn parse(argv: &[String]) -> Parsed {
    let actions = [
        "tabs", "inspect", "result", "view", "auto", "vp", "patterns", "events", "low", "monitor",
    ];
    let mut args = Args {
        url: std::env::var("CHART_ASSISTANT_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8735".into()),
        tab: None,
        action: String::new(),
        subaction: None,
        values: BTreeMap::new(),
    };
    let mut context = String::new();
    let mut i = 0;
    let mut positional: Option<String> = None;
    let mut unknown = vec![];
    let mut literal = false;
    while i < argv.len() {
        let token = &argv[i];
        if !literal && matches!(token.as_str(), "-h" | "--help") {
            return Parsed::Help(help_for(&context).into());
        }
        if !literal && token == "--" {
            literal = true;
            i += 1;
            continue;
        }
        if !literal && token.starts_with('-') && token != "-" && token.parse::<f64>().is_err() {
            let (name, inline) = token
                .split_once('=')
                .map_or((token.as_str(), None), |(k, v)| (k, Some(v.to_string())));
            let name = name.strip_prefix("--").unwrap_or(name);
            let available = specs(&context);
            let matched: Vec<_> = available
                .iter()
                .filter(|k| **k == name || k.starts_with(name))
                .copied()
                .collect();
            let key = if available.contains(&name) {
                name
            } else if matched.len() == 1 {
                matched[0]
            } else if matched.len() > 1 {
                return error(
                    &context,
                    &format!(
                        "ambiguous option: {token} could match {}",
                        matched
                            .iter()
                            .map(|k| format!("--{k}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            } else {
                unknown.push(token.clone());
                i += 1;
                continue;
            };
            let value = if let Some(v) = inline {
                v
            } else {
                i += 1;
                if i >= argv.len()
                    || (argv[i].starts_with('-')
                        && argv[i].parse::<f64>().is_err()
                        && !(key == "cursor" && integer(&argv[i]).is_some()))
                {
                    return error(
                        &context,
                        &format!("argument --{key}: expected one argument"),
                    );
                }
                argv[i].clone()
            };
            if let Some(choices) = choices(&context, key) {
                if !choices.contains(&value.as_str()) {
                    return error(
                        &context,
                        &format!(
                            "argument --{key}: invalid choice: '{value}' (choose from {})",
                            list_choices(choices)
                        ),
                    );
                }
            }
            let value = if key == "cursor" {
                match integer(&value) {
                    Some(s) => s,
                    None => {
                        return error(
                            &context,
                            &format!("argument --cursor: invalid int value: '{value}'"),
                        )
                    }
                }
            } else if key == "max-atr" {
                let n = match value.parse::<f64>() {
                    Ok(n) => n,
                    Err(_) => {
                        return error(
                            &context,
                            &format!("argument --max-atr: invalid float value: '{value}'"),
                        )
                    }
                };
                if ![0.25, 0.5, 1.0].contains(&n) {
                    return error(
                        &context,
                        &format!(
                            "argument --max-atr: invalid choice: {n:?} (choose from 0.25, 0.5, 1)"
                        ),
                    );
                }
                value
            } else {
                value
            };
            match key {
                "url" => args.url = value,
                "tab" => args.tab = Some(value),
                _ => {
                    args.values.insert(key.into(), value);
                }
            }
            i += 1;
            continue;
        }
        if args.action.is_empty() {
            if !actions.contains(&token.as_str()) {
                return error(
                    "",
                    &format!(
                        "argument action: invalid choice: '{token}' (choose from {})",
                        list_choices(&actions)
                    ),
                );
            }
            args.action = token.clone();
            context = token.clone();
        } else if matches!(args.action.as_str(), "events" | "monitor") && args.subaction.is_none() {
            let sub = if args.action == "events" {
                vec!["list", "show"]
            } else {
                vec!["status", "start", "pause"]
            };
            if !sub.contains(&token.as_str()) {
                return error(
                    &context,
                    &format!(
                        "argument {}_action: invalid choice: '{token}' (choose from {})",
                        args.action.trim_end_matches('s'),
                        list_choices(&sub)
                    ),
                );
            }
            args.subaction = Some(token.clone());
            context = format!("{} {token}", args.action);
        } else if matches!(args.action.as_str(), "result" | "auto") && positional.is_none() {
            if args.action == "auto" && !["on", "off"].contains(&token.as_str()) {
                return error(
                    &context,
                    &format!("argument enabled: invalid choice: '{token}' (choose from on, off)"),
                );
            }
            positional = Some(token.clone());
        } else {
            unknown.push(token.clone());
        }
        i += 1;
    }
    let required = if args.action.is_empty() {
        vec!["action"]
    } else if matches!(args.action.as_str(), "events" | "monitor") && args.subaction.is_none() {
        if args.action == "events" {
            vec!["event_action"]
        } else {
            vec!["monitor_action"]
        }
    } else {
        match context.as_str() {
            "result" if positional.is_none() => vec!["id"],
            "auto" if positional.is_none() => vec!["enabled"],
            "patterns" | "vp" | "low" if !args.values.contains_key("symbol") => vec!["--symbol"],
            "events show" if !args.values.contains_key("id") => vec!["--id"],
            _ => vec![],
        }
    };
    if !required.is_empty() {
        return error(
            &context,
            &format!(
                "the following arguments are required: {}",
                required.join(", ")
            ),
        );
    }
    if !unknown.is_empty() {
        return error(
            "",
            &format!("unrecognized arguments: {}", unknown.join(" ")),
        );
    }
    if let Some(v) = positional {
        args.values.insert(
            if args.action == "result" {
                "id"
            } else {
                "enabled"
            }
            .into(),
            v,
        );
    }
    for (k, v) in match context.as_str() {
        "vp" => vec![("as-of", "latest")],
        "patterns" => vec![("tf", "D"), ("kind", "horizontal")],
        "events list" => vec![("cursor", "0")],
        "low" => vec![
            ("tf", "D"),
            ("as-of", "latest"),
            ("max-atr", "0.5"),
            ("strategy", "both"),
        ],
        _ => vec![],
    } {
        args.values.entry(k.into()).or_insert(v.into());
    }
    if let Err(msg) = crate::http::BaseUrl::parse(&args.url) {
        return error("", &msg);
    }
    Parsed::Run(args)
}
fn integer(s: &str) -> Option<String> {
    let s = s.trim();
    let (negative, s) = if let Some(v) = s.strip_prefix('-') {
        (true, v)
    } else {
        (false, s.strip_prefix('+').unwrap_or(s))
    };
    if s.is_empty()
        || s.starts_with('_')
        || s.ends_with('_')
        || s.contains("__")
        || !s.chars().all(|c| c.is_ascii_digit() || c == '_')
    {
        return None;
    }
    let s = s.replace('_', "");
    let s = s.trim_start_matches('0');
    Some(if s.is_empty() {
        "0".into()
    } else {
        format!("{}{s}", if negative { "-" } else { "" })
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_command_does_not_run() {
        assert!(matches!(
            parse(&["--url".into(), "http://localhost:1".into()]),
            Parsed::Error(_)
        ));
    }
    #[test]
    fn cursor() {
        assert_eq!(integer("-000_123"), Some("-123".into()));
        assert_eq!(integer("1__2"), None);
    }
}
