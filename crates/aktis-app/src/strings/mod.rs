//! UI text (M21 task 9): every string the app shows comes from a table here, one per
//! language.
//!
//! `strings!` in `en.rs` lists each string once, with its English text, and defines
//! [`Strings`] (one `&'static str` field per string) and the English table [`EN`]. Another
//! language is a `const` of type [`Strings`] in its own file; the compiler then refuses it
//! until every field is filled. Code reads the current table with [`tr`] (`tr().save`) and
//! fills placeholders such as `{name}` with [`fill`].

use std::fmt::{Display, Write as _};
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// Defines [`Strings`] and [`EN`] from `name: "English text",` lines.
macro_rules! strings {
    ($($name:ident: $en:expr,)*) => {
        /// The UI text of one language: one field per string, named after its English text.
        #[allow(missing_docs)]
        // The macOS menu bar's strings (`menu_bar.rs`) are read only on macOS; the macOS
        // build still reports a string nothing reads.
        #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
        pub(crate) struct Strings {
            $(pub(crate) $name: &'static str,)*
        }

        /// The English table.
        pub(crate) const EN: Strings = Strings {
            $($name: $en,)*
        };
    };
}

mod en;
mod zh_hans;

pub(crate) use en::{EN, Strings};
pub(crate) use zh_hans::ZH_HANS;

/// A language the UI can be shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    /// English (the reference table).
    #[default]
    En,
    /// Simplified Chinese (M23 task 5).
    ZhHans,
}

impl Lang {
    /// Every language, in menu order.
    pub const ALL: [Lang; 2] = [Lang::En, Lang::ZhHans];

    /// Its name in its own language, as Edit › Language lists it (the same in every
    /// table).
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhHans => "简体中文",
        }
    }

    /// Its Minecraft language code, which picks a shader pack's `lang/<code>.lang`.
    pub fn minecraft_code(self) -> &'static str {
        match self {
            Lang::En => "en_us",
            Lang::ZhHans => "zh_cn",
        }
    }

    /// Its table.
    pub(crate) fn strings(self) -> &'static Strings {
        match self {
            Lang::En => &EN,
            Lang::ZhHans => &ZH_HANS,
        }
    }
}

/// The language in use, as `Lang::ALL`'s index.
static LANG: AtomicU8 = AtomicU8::new(0);

/// Sets the language the UI is shown in.
pub fn set_lang(lang: Lang) {
    let i = Lang::ALL.iter().position(|l| *l == lang).unwrap_or(0);
    LANG.store(i as u8, Ordering::Relaxed);
}

/// The language the UI is shown in.
pub fn lang() -> Lang {
    Lang::ALL
        .get(usize::from(LANG.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or_default()
}

/// The current language's table.
pub(crate) fn tr() -> &'static Strings {
    lang().strings()
}

/// `template` with each `{name}` replaced by its value from `args`; `{{` and `}}` stand for
/// braces. A placeholder without a value is left as it is.
pub(crate) fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('{')
            && let Some(end) = tail.find('}')
            && let Some((_, value)) = args.iter().find(|(name, _)| *name == &tail[1..end])
        {
            let _ = write!(out, "{value}");
            rest = &tail[end + 1..];
            continue;
        }
        out.push_str(&tail[..1]);
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
