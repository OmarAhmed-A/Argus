//! The installed font families come from DirectWrite; here the font choice
//! offers none to pick from and cannot vouch for a name.
use argus_core::i18n::Locale;
use argus_view_logic::fonts::Family;

pub(crate) fn installed_families(_locale: Locale) -> Vec<Family> {
    Vec::new()
}

pub(crate) fn family_usable(_name: &str) -> Option<bool> {
    None
}
