//! `@container` queries: a name, and conditions on the size of the container.

use crate::{
    condition::{self, Condition},
    media::{self, Feature},
    selector::trim,
    tokenizer::Token,
};

/// What a container is like when it is asked about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerSize {
    /// Of the content box.
    pub width: f32,
    pub height: f32,
    /// What `em` and `rem` in the query are.
    pub font_size: f32,
    pub root_font_size: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContainerQuery {
    /// The query is only asked of containers with this name.
    pub name: Option<String>,
    /// `None` asks no more than that there be such a container.
    condition: Option<Condition<Feature>>,
}

impl ContainerQuery {
    pub(crate) fn parse(tokens: &[Token]) -> Self {
        let mut rest = trim(tokens);
        let mut name = None;
        if let Some(Token::Ident(word)) = rest.first()
            && !word.eq_ignore_ascii_case("not")
        {
            name = Some(word.clone());
            rest = trim(&rest[1..]);
        }
        let condition = match (&name, rest) {
            (Some(_), []) => None,
            _ => Some(condition::parse(rest, &leaf)),
        };
        Self { name, condition }
    }

    /// Whether answering takes the container's height as well as its width.
    pub fn needs_height(&self) -> bool {
        let asks =
            |f: &Feature| matches!(f, Feature::Size { height: true, .. } | Feature::Portrait(_));
        self.condition.as_ref().is_some_and(|c| c.any(&asks))
    }

    /// Whether there is anything to ask of the container's size at all.
    pub fn needs_size(&self) -> bool {
        self.condition.is_some()
    }

    pub fn matches(&self, size: &ContainerSize) -> bool {
        self.condition.as_ref().is_none_or(|condition| {
            condition.evaluate(&|feature| feature.holds_of(size)) == Some(true)
        })
    }
}

/// A feature as it is written between brackets. Only the size of the container
/// can be asked about.
fn leaf(function: Option<&str>, tokens: &[Token]) -> Condition<Feature> {
    // Text runs left to right, so the logical names are the plain ones.
    let tokens: Vec<Token> = tokens
        .iter()
        .map(|token| match token {
            Token::Ident(name) => Token::Ident(
                name.to_ascii_lowercase()
                    .replace("inline-size", "width")
                    .replace("block-size", "height"),
            ),
            other => other.clone(),
        })
        .collect();
    let found = media::leaf(function, &tokens);
    let of_size = |f: &Feature| matches!(f, Feature::Size { .. } | Feature::Portrait(_));
    if found.any(&|f| !of_size(f)) {
        Condition::Unknown
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;

    #[test]
    fn queries_about_size() {
        let size = ContainerSize {
            width: 400.0,
            height: 200.0,
            font_size: 20.0,
            root_font_size: 10.0,
        };
        let query = |s: &str| ContainerQuery::parse(&tokenize(s));
        for yes in [
            "(min-width: 400px)",
            "(width >= 20em)",
            "(width <= 40rem)",
            "(inline-size > 399px)",
            "(100px < block-size < 300px)",
            "card (orientation: landscape)",
            "not (width > 400px)",
            "(width > 1px) and (height > 1px)",
            "card",
        ] {
            assert!(query(yes).matches(&size), "{yes}");
        }
        for no in [
            "(width > 400px)",
            "(width > 21em)",
            "(hover: hover)",
            "not (hover: hover)",
            "(prefers-color-scheme: light)",
            "style(--a: 1)",
            "(width > 1px), (width > 1px)",
            "",
        ] {
            assert!(!query(no).matches(&size), "{no}");
        }
        assert_eq!(query("card (width > 1px)").name.as_deref(), Some("card"));
        assert_eq!(query("not (width > 1px)").name, None);
        assert!(!query("(width > 1px)").needs_height());
        assert!(query("(width > 1px) or (height > 1px)").needs_height());
    }
}
