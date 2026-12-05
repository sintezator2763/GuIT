use std::sync::atomic::{AtomicBool, Ordering};

static RUSSIAN: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_russian(enabled: bool) {
    RUSSIAN.store(enabled, Ordering::Relaxed);
}

pub(crate) fn russian() -> bool {
    RUSSIAN.load(Ordering::Relaxed)
}

macro_rules! tr {
    ($english:literal, $russian:literal) => {
        if $crate::i18n::russian() {
            $russian
        } else {
            $english
        }
    };
}

macro_rules! trf {
    ($english:literal, $russian:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::russian() {
            format!($russian $(, $arg)*)
        } else {
            format!($english $(, $arg)*)
        }
    };
}
