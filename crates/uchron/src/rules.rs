//! The rules an operator writes: which changes the patch is expected to make, and which requests were the attack.

use crate::{Res, compare::Diff};

#[derive(Clone)]
pub enum Rule {
    All,
    No(u64),
    /// Requests that carry this header, in lower case.
    Header(String),
    /// Requests whose target starts so.
    Path(String),
    /// This change and no other, on whichever page it shows.
    Change(String, String),
    /// A number of these that became another number of them, on whichever page it shows.
    Number(String),
    /// Changes of nothing but blanks.
    Blanks,
    /// What stands on a line with this text, on every machine, patched or not.
    Line(String),
}

impl Rule {
    /// `all`, `none`, request numbers, `header:NAME`, `path:/PREFIX`, `change:WAS=>NOW`, `number:UNIT`, `line:TEXT`
    /// and `blanks`, separated by commas.
    pub fn parse(list: &str) -> Res<Vec<Rule>> {
        let mut rules = Vec::new();
        for r in list.split(',').map(str::trim).filter(|r| !r.is_empty() && *r != "none") {
            rules.push(match r.split_once(':') {
                None if r == "all" => Rule::All,
                None if r == "blanks" => Rule::Blanks,
                Some(("header", name)) if !name.is_empty() => Rule::Header(name.to_ascii_lowercase()),
                Some(("path", prefix)) if prefix.starts_with('/') => Rule::Path(prefix.to_string()),
                Some(("number", unit)) if !unit.is_empty() => Rule::Number(unit.into()),
                Some(("line", text)) if !text.is_empty() => Rule::Line(text.into()),
                Some(("change", c)) if c.split_once("=>").is_some_and(|(was, now)| was != now) => {
                    let (was, now) = c.split_once("=>").unwrap_or_default();
                    Rule::Change(was.into(), now.into())
                }
                _ => Rule::No(r.parse().map_err(|_| {
                    format!(
                        "a rule is all, none, a request number, header:NAME, path:/PREFIX, change:WAS=>NOW, \
                         number:UNIT, line:TEXT or blanks, not {r:?}"
                    )
                })?),
            });
        }
        Ok(rules)
    }

    /// The requests `--attack` names, each rule with the words it was written in.
    pub fn attack(list: &str) -> Res<Vec<(String, Rule)>> {
        let words = list.split(',').map(str::trim).filter(|r| !r.is_empty() && *r != "none").map(String::from);
        let rules: Vec<(String, Rule)> = words.zip(Rule::parse(list)?).collect();
        match rules.iter().find(|(_, r)| matches!(r, Rule::All) || r.about_content()) {
            Some((word, _)) => Err(format!("--attack names requests, and {word} does not").into()),
            None => Ok(rules),
        }
    }

    /// The requests a flag names before they come: by their target or a header.
    pub fn requests(flag: &str, list: &str) -> Res<Vec<Rule>> {
        let rules = Rule::parse(list)?;
        match rules.iter().all(|r| matches!(r, Rule::Path(_) | Rule::Header(_))) {
            true => Ok(rules),
            false => Err(format!("{flag} takes path:/PREFIX and header:NAME, not {list:?}").into()),
        }
    }

    /// Whether the rule is about this request, whatever its answer.
    pub fn names(&self, no: u64, target: &str, marks: &[String]) -> bool {
        match self {
            Rule::All => true,
            Rule::No(n) => *n == no,
            Rule::Header(name) => marks.iter().any(|m| m == name),
            Rule::Path(prefix) => target.starts_with(prefix.as_str()),
            Rule::Change(..) | Rule::Number(_) | Rule::Blanks | Rule::Line(_) => false,
        }
    }

    /// Whether it is about what a page tells, whichever page that is.
    pub fn about_content(&self) -> bool {
        matches!(self, Rule::Change(..) | Rule::Number(_) | Rule::Blanks | Rule::Line(_))
    }

    /// Whose numbers may be any, if this rule is about that.
    pub fn unit(&self) -> Option<String> {
        match self {
            Rule::Number(unit) => Some(unit.clone()),
            _ => None,
        }
    }

    /// The text whose lines are not compared, if this rule is about that.
    pub fn line(&self) -> Option<String> {
        match self {
            Rule::Line(text) => Some(text.clone()),
            _ => None,
        }
    }

    pub fn covers(&self, no: u64, target: &str, marks: &[String], d: &Diff) -> bool {
        match self {
            Rule::Change(was, now) => d.was == *was && d.now == *now,
            Rule::Number(unit) => d.unit.as_ref() == Some(unit),
            Rule::Blanks => blank(d),
            Rule::Line(_) => false, // nothing on such a line gets as far as this
            _ => self.names(no, target, marks),
        }
    }
}

/// Whether nothing but blanks differs.
pub fn blank(d: &Diff) -> bool {
    d.was.chars().chain(d.now.chars()).all(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::tests::change;

    #[test]
    fn rules_cover_only_what_they_name() {
        let shell = change("/old/vendor/phpunit/eval-stdin.php", &["host", "x-guest"], (200, 404), &[("a", "b")]);
        let door = change("/assets/door.php", &["host", "x-guest"], (200, 404), &[("a", "b")]);
        let covers = |rules: &str| {
            let rules = Rule::parse(rules).unwrap();
            [(4, &shell), (5, &door)]
                .iter()
                .all(|(no, c)| rules.iter().any(|r| r.covers(*no, &c.target, &c.marks, &c.diffs[0])))
        };
        assert!(!covers("none") && !covers(""));
        assert!(covers("header:X-Guest") && !covers("header:cookie"));
        assert!(!covers("path:/old/") && covers("path:/old/, 5") && covers("4,5") && !covers("4"));
        assert!(covers("all") && covers("change:a=>b") && !covers("change:a=>c") && !covers("blanks"));
        for wrong in ["path:old", "sometimes", "change:a", "change:a=>a"] {
            assert!(Rule::parse(wrong).is_err(), "{wrong}");
        }
        assert_eq!(
            Rule::attack("57, path:/old/").unwrap().iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
            ["57", "path:/old/"]
        );
        assert!(Rule::attack("all").is_err() && Rule::attack("change:a=>b").is_err());
        assert!(Rule::attack("number:KiB").is_err());
    }

    #[test]
    fn a_change_and_blanks_are_told_apart_from_what_else_changed_on_the_page() {
        let mut page =
            change("/", &[], (200, 200), &[("28.4.0", "28.5.0"), ("", "\n\t"), ("3 open", "4 open"), ("18", "19")]);
        page.diffs[3].unit = Some("KiB".into());
        let rules = Rule::parse("change:28.4.0=>28.5.0,blanks,number:KiB").unwrap();
        let left: Vec<&str> = page
            .diffs
            .iter()
            .filter(|d| !rules.iter().any(|r| r.covers(1, &page.target, &page.marks, d)))
            .map(|d| d.now.as_str())
            .collect();
        assert_eq!(left, ["4 open"]);
    }
}
