//! The system language and number format, read through the framework's craft-i18n.

use super::Lang;
#[cfg(any(test, feature = "testing", target_arch = "wasm32"))]
use super::lang_from_tag;

/// Resolve Auto against the current registry: the framework reads the system's language
/// preferences once and matches them against the offered languages (English when none fits).
pub fn system_lang() -> Lang {
    #[cfg(any(test, feature = "testing"))]
    {
        TEST_SYSTEM_TAGS.with(|tags| resolve(&tags.borrow()))
    }
    // The web can leave out a registered language for want of a font (`super::offered`), which the
    // framework doesn't know: the browser's next language is then tried.
    #[cfg(all(not(any(test, feature = "testing")), target_arch = "wasm32"))]
    {
        static BROWSER_TAGS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| sys_locale::get_locales().take(64).collect());
        resolve(&BROWSER_TAGS)
    }
    #[cfg(all(not(any(test, feature = "testing")), not(target_arch = "wasm32")))]
    {
        let i18n = super::framework_i18n();
        Lang::from_code(i18n.code(i18n.system_lang())).unwrap_or(Lang::EN)
    }
}

/// Whether languages are offered as in the web build ([`super::offered`]).
pub(super) fn on_web() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if TEST_ON_WEB.get() {
        return true;
    }
    cfg!(target_arch = "wasm32")
}

/// The first of `tags` (most preferred first) that is offered; English if none is. The web build
/// passes the browser's list, tests their own so they do not depend on the developer's locale.
#[cfg(any(test, feature = "testing", target_arch = "wasm32"))]
fn resolve(tags: &[String]) -> Lang {
    tags.iter().find_map(|tag| lang_from_tag(tag)).unwrap_or(Lang::EN)
}

/// The decimal separator of the system's number format, when it is `.` or `,`: Photoshop's numeric
/// fields take only that one (a German system refuses a typed `.`). `None` where the system sets
/// none or another symbol: the fields then take both.
pub fn decimal_separator() -> Option<char> {
    // Tests take both separators, whatever the developer's own number format is.
    #[cfg(any(test, feature = "testing"))]
    {
        None
    }
    #[cfg(not(any(test, feature = "testing")))]
    {
        craft::i18n::Region::system().decimal.filter(|c| matches!(c, '.' | ','))
    }
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    // Keep ordinary tests independent of the developer's locale, without mutating OS or
    // process-global preferences. Startup tests supply the OS result on their own thread.
    static TEST_SYSTEM_TAGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_ON_WEB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `run` with languages offered as in the web build.
#[cfg(any(test, feature = "testing"))]
pub fn as_on_web<R>(run: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_ON_WEB.set(self.0);
        }
    }
    let _restore = Restore(TEST_ON_WEB.replace(true));
    run()
}

#[cfg(any(test, feature = "testing"))]
pub fn with_system_tags<R>(tags: &[&str], run: impl FnOnce() -> R) -> R {
    struct Restore(Vec<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_SYSTEM_TAGS.set(std::mem::take(&mut self.0));
        }
    }
    let _restore = Restore(TEST_SYSTEM_TAGS.replace(tags.iter().map(|tag| (*tag).to_owned()).collect()));
    run()
}
