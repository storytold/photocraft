//! Printing through the XDG Print portal (`org.freedesktop.portal.Print`): the system print
//! dialog, which a sandboxed app can reach without a CUPS socket. The engine prints over IPP
//! when it can reach a print server (`photocraft-ipp`); this is its fallback when it cannot, and
//! the only route with `PHOTOCRAFT_PRINT_PORTAL=1` (`0` disables it). `PreparePrint` shows the
//! dialog seeded with the job's copies and paper; `Print` hands it the PDF. Both answer through a
//! `Request` object's `Response` signal, which this module waits for on its own thread so the
//! window keeps painting while the dialog is open; the outcome goes to the log.
//! https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Print.html

#[cfg(target_os = "linux")]
use photocraft_engine::print_cmds::{PrintJob, Spooler, SystemPrintOutcome};
use photocraft_engine::print_cmds::{SystemPrintDuplex, SystemPrintSettings};

/// The spooler to install on the session, unless `PHOTOCRAFT_PRINT_PORTAL=0`. The portal itself
/// is looked up per job, so a missing one costs nothing at start-up.
#[cfg(target_os = "linux")]
pub fn spooler() -> Option<Spooler> {
    let setting = std::env::var("PHOTOCRAFT_PRINT_PORTAL").ok();
    if setting.as_deref() == Some("0") {
        return None;
    }
    Some(Spooler { name: "portal", preferred: setting.as_deref() == Some("1"), run: std::sync::Arc::new(print) })
}

/// Opens the system print dialog for the job and returns as soon as it is up.
#[cfg(target_os = "linux")]
fn print(job: &PrintJob) -> Result<String, String> {
    let conn = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.method_timeout(std::time::Duration::from_secs(5)).build())
        .map_err(|e| format!("no session bus for the print portal ({e}); print to PDF instead"))?;
    let proxy = portal(&conn)?;
    let version: u32 = proxy.get_property("version").map_err(|e| format!("no print portal on this desktop ({e}); print to PDF instead"))?;
    if version < 3 {
        return Err(format!("print portal version {version} cannot restrict output to PDF; print to PDF instead"));
    }
    // The document goes to a private temporary file (0600, created atomically by `tempfile`),
    // not a guessable name in a shared /tmp. The guard owns the file: it lives on the portal
    // thread until the dialog is done, and a failure to start that thread drops it here.
    let mut file = tempfile::Builder::new().prefix("photocraft-print-").suffix(".pdf").tempfile().map_err(|e| format!("cannot create the print file: {e}"))?;
    std::io::Write::write_all(&mut file, &job.pdf).map_err(|e| format!("cannot write the print file: {e}"))?;
    let (title, settings, page_setup) = (job.title.clone(), settings(job), page_setup(job));
    std::thread::Builder::new()
        .name("print-portal".into())
        .spawn(move || {
            let outcome = dialog(&conn, &title, &settings, &page_setup, file.path());
            drop(file);
            match outcome {
                Ok(SystemPrintOutcome::Printed) => log::info!("print portal (v{version}): printed through the system print dialog"),
                Ok(SystemPrintOutcome::Cancelled) => log::info!("print portal (v{version}): cancelled in the print dialog"),
                Ok(SystemPrintOutcome::Unavailable) => log::warn!("print portal (v{version}): became unavailable while the print dialog was open"),
                Err(e) => log::warn!("print portal (v{version}): {e}"),
            }
        })
        .map_err(|e| format!("cannot start the print thread: {e}"))?;
    Ok("the system print dialog".into())
}

#[cfg(target_os = "linux")]
pub(crate) enum ConfirmError {
    /// No session bus or print portal was available before any dialog request was submitted.
    Unavailable(String),
    /// A portal request had started; falling back could submit the same job a second time.
    Active(String),
}

/// Shows the portal's confirmation dialog and waits for its final print/cancel result.
#[cfg(target_os = "linux")]
pub(crate) fn confirm(pdf: &std::path::Path, settings: &SystemPrintSettings) -> Result<SystemPrintOutcome, ConfirmError> {
    let conn = zbus::blocking::connection::Builder::session()
        // Portal methods return request handles immediately; the separate Response signal owns
        // the long user-interaction wait. Keep calls (including Request.Close on timeout) short.
        .and_then(|builder| builder.method_timeout(std::time::Duration::from_secs(5)).build())
        .map_err(|e| ConfirmError::Unavailable(format!("no session bus for the print portal ({e})")))?;
    // Establish that the portal exists before entering the active request path. From this point
    // onward an error must be reported, not converted to a spooler fallback: PreparePrint or
    // Print may already have reached the desktop and retrying could duplicate the job.
    let proxy = portal(&conn).map_err(ConfirmError::Unavailable)?;
    let version: u32 = proxy.get_property("version").map_err(|e| ConfirmError::Unavailable(format!("no print portal on this desktop ({e})")))?;
    if version < 3 {
        return Err(ConfirmError::Unavailable(format!("print portal version {version} cannot restrict output to PDF")));
    }
    let values = system_settings(settings);
    let page_setup = page_setup_for(settings.paper, settings.landscape);
    dialog(&conn, &settings.title, &values, &page_setup, pdf).map_err(ConfirmError::Active)
}

#[cfg(target_os = "linux")]
fn portal(conn: &zbus::blocking::Connection) -> Result<zbus::blocking::Proxy<'static>, String> {
    zbus::blocking::Proxy::new(conn, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Print")
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
type PortalSignal = (zbus::blocking::Proxy<'static>, zbus::proxy::SignalStream<'static>);

/// Subscribes before the portal method is called, so an immediate response cannot be missed.
#[cfg(target_os = "linux")]
fn wait(conn: &zbus::blocking::Connection, sender: &str, token: &str) -> Result<PortalSignal, String> {
    let path = request_path(sender, token);
    let request = zbus::blocking::Proxy::new(conn, "org.freedesktop.portal.Desktop", path, "org.freedesktop.portal.Request").map_err(|e| e.to_string())?;
    let signals = futures_lite::future::block_on(request.inner().receive_signal("Response")).map_err(|e| e.to_string())?;
    Ok((request, signals))
}

/// Waits at most ten minutes for a portal request and closes it when that deadline expires.
#[cfg(target_os = "linux")]
fn response(
    request: zbus::blocking::Proxy<'static>,
    mut signals: zbus::proxy::SignalStream<'static>,
) -> Result<Option<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>, String> {
    use futures_lite::StreamExt;
    let next = futures_lite::future::block_on(futures_lite::future::race(async { Some(signals.next().await) }, async {
        async_io::Timer::after(std::time::Duration::from_secs(600)).await;
        None
    }));
    let message = match next {
        Some(Some(message)) => message,
        Some(None) => return Err("the print portal went away".into()),
        None => {
            let _: Result<(), _> = request.call("Close", &());
            return Err("the print portal did not respond within 10 minutes; the job may already be queued, so check the print queue before retrying".into());
        }
    };
    let (code, results): (u32, std::collections::HashMap<String, zbus::zvariant::OwnedValue>) =
        message.body().deserialize().map_err(|e| format!("odd portal reply: {e}"))?;
    interpret_response(code, results)
}

#[cfg(target_os = "linux")]
fn interpret_response(
    code: u32,
    results: std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
) -> Result<Option<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>, String> {
    match code {
        0 => Ok(Some(results)),
        1 => Ok(None),
        _ => Err("the print dialog failed".into()),
    }
}

/// `PreparePrint` then `Print`, each waited for on its request's `Response` signal.
#[cfg(target_os = "linux")]
fn dialog(
    conn: &zbus::blocking::Connection,
    title: &str,
    settings: &[(String, Seed)],
    page_setup: &[(String, Seed)],
    pdf: &std::path::Path,
) -> Result<SystemPrintOutcome, String> {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedObjectPath, Value};
    type Dict<'a> = HashMap<&'a str, Value<'a>>;
    fn as_dict(pairs: &[(String, Seed)]) -> HashMap<String, Value<'static>> {
        pairs
            .iter()
            .map(|(k, v)| {
                let value = match v {
                    Seed::Text(t) => Value::from(t.clone()),
                    Seed::Mm(mm) => Value::from(*mm),
                };
                (k.clone(), value)
            })
            .collect()
    }
    let proxy = portal(conn)?;
    let sender = conn.unique_name().map(|n| n.as_str().to_string()).ok_or("the bus connection has no name")?;

    let token = format!("photocraft_prepare_{}", nonce());
    let (request, signals) = wait(conn, &sender, &token)?;
    let mut options: Dict<'_> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("supported_output_file_formats", Value::from(vec!["pdf".to_string()]));
    let _: OwnedObjectPath =
        proxy.call("PreparePrint", &("", title, as_dict(settings), as_dict(page_setup), options)).map_err(|e| format!("PreparePrint failed: {e}"))?;
    let Some(results) = response(request, signals)? else { return Ok(SystemPrintOutcome::Cancelled) };
    let prepared = results.get("token").and_then(|v| u32::try_from(v.clone()).ok()).ok_or("the print dialog gave no token")?;

    let file = std::fs::File::open(pdf).map_err(|e| format!("cannot reopen the print file: {e}"))?;
    let token = format!("photocraft_print_{}", nonce());
    let (request, signals) = wait(conn, &sender, &token)?;
    let mut options: Dict<'_> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("token", Value::from(prepared));
    let fd = zbus::zvariant::Fd::from(std::os::fd::AsFd::as_fd(&file));
    let _: OwnedObjectPath = proxy.call("Print", &("", title, fd, options)).map_err(|e| format!("Print failed: {e}"))?;
    if response(request, signals)?.is_none() {
        return Ok(SystemPrintOutcome::Cancelled);
    }
    Ok(SystemPrintOutcome::Printed)
}

#[cfg(target_os = "linux")]
fn nonce() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ N.fetch_add(1, Ordering::Relaxed)
}

/// The request object the portal answers on: the sender's unique name without its colon and
/// with dots as underscores, then the handle token.
fn request_path(unique_name: &str, token: &str) -> String {
    format!("/org/freedesktop/portal/desktop/request/{}/{token}", unique_name.trim_start_matches(':').replace('.', "_"))
}

/// A value seeded into the dialog: GtkPrintSettings are strings; a GtkPageSetup's sizes are
/// doubles in millimetres (`gtk_paper_size_new_from_gvariant` ignores anything else).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
enum Seed {
    Text(String),
    Mm(f64),
}

fn text(s: &str) -> Seed {
    Seed::Text(s.to_string())
}

/// The standard paper sizes, as (PWG name, PPD name, width mm, height mm), portrait. GTK's
/// print settings take the PWG name; its page setup finds the size by the PPD name.
const PAPERS: [(&str, &str, f64, f64); 9] = [
    ("na_letter", "Letter", 215.9, 279.4),
    ("na_legal", "Legal", 215.9, 355.6),
    ("na_ledger", "Ledger", 279.4, 431.8),
    ("iso_a3", "A3", 297.0, 420.0),
    ("iso_a4", "A4", 210.0, 297.0),
    ("iso_a5", "A5", 148.0, 210.0),
    ("na_index-4x6", "4x6", 101.6, 152.4),
    ("na_5x7", "5x7", 127.0, 177.8),
    ("iso_c5", "EnvC5", 162.0, 229.0),
];

const MM_PER_PT: f64 = 25.4 / 72.0;

type Paper = (&'static str, &'static str, f64, f64);

/// The job's paper: its row in `PAPERS` when it is a standard size, and the portrait size in
/// millimetres.
fn paper(paper_pt: (f64, f64)) -> (Option<&'static Paper>, f64, f64) {
    let (w, h) = (paper_pt.0.min(paper_pt.1) * MM_PER_PT, paper_pt.0.max(paper_pt.1) * MM_PER_PT);
    let row = PAPERS.iter().find(|(_, _, pw, ph)| (pw - w).abs() < 1.0 && (ph - h).abs() < 1.0);
    (row, w, h)
}

fn orientation(landscape: bool) -> Seed {
    text(if landscape { "landscape" } else { "portrait" })
}

/// `PreparePrint`'s settings (GtkPrintSettings keys, string values).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn settings_for(copies: u32, paper_pt: (f64, f64), landscape: bool) -> Vec<(String, Seed)> {
    let (row, w, h) = paper(paper_pt);
    let mut v = vec![("n-copies".into(), text(&copies.to_string())), ("orientation".into(), orientation(landscape))];
    match row {
        Some((pwg, _, _, _)) => v.push(("paper-format".into(), text(pwg))),
        None => v.extend([("paper-width".into(), text(&format!("{w:.2}"))), ("paper-height".into(), text(&format!("{h:.2}")))]),
    }
    v
}

/// `PreparePrint`'s page setup (GtkPageSetup keys): the size in millimetres, found by its PPD
/// name when it has one, else a custom size named by its dimensions.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn page_setup_for(paper_pt: (f64, f64), landscape: bool) -> Vec<(String, Seed)> {
    let (row, w, h) = paper(paper_pt);
    let mut v = vec![("Orientation".into(), orientation(landscape)), ("Width".into(), Seed::Mm(w)), ("Height".into(), Seed::Mm(h))];
    match row {
        Some((_, ppd, _, _)) => v.push(("PPDName".into(), text(ppd))),
        None => v.push(("Name".into(), text(&format!("custom_{w:.0}x{h:.0}mm")))),
    }
    v
}

#[cfg(target_os = "linux")]
/// Converts an engine print job into the portal's initial GtkPrintSettings values.
fn settings(job: &PrintJob) -> Vec<(String, Seed)> {
    let mut values = settings_for(job.copies, job.paper, job.landscape);
    if let Some(printer) = job.printer.as_deref() {
        values.push(("printer".into(), text(printer)));
    }
    values.push(("collate".into(), text(if job.collate { "true" } else { "false" })));
    if let Some(duplex) = job.duplex {
        let value = match duplex {
            craft_print::Duplex::Off => "simplex",
            craft_print::Duplex::LongEdge => "horizontal",
            craft_print::Duplex::ShortEdge => "vertical",
        };
        values.push(("duplex".into(), text(value)));
    }
    values.extend(
        job.options
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "media" | "orientation-requested"))
            .map(|(key, value)| (format!("cups-{key}"), text(value))),
    );
    values
}

#[cfg(target_os = "linux")]
/// Converts an engine print job into the portal's initial GtkPageSetup values.
fn page_setup(job: &PrintJob) -> Vec<(String, Seed)> {
    page_setup_for(job.paper, job.landscape)
}

/// Converts native-confirmation settings to GtkPrintSettings, retaining safe CUPS options.
fn system_settings(settings: &SystemPrintSettings) -> Vec<(String, Seed)> {
    let mut values = settings_for(settings.copies, settings.paper, settings.landscape);
    if let Some(printer) = settings.printer.as_deref() {
        values.push(("printer".into(), text(printer)));
    }
    values.push(("collate".into(), text(if settings.collate { "true" } else { "false" })));
    if let Some(duplex) = settings.duplex {
        let value = match duplex {
            SystemPrintDuplex::Simplex => "simplex",
            SystemPrintDuplex::LongEdge => "horizontal",
            SystemPrintDuplex::ShortEdge => "vertical",
        };
        values.push(("duplex".into(), text(value)));
    }
    values.extend(
        settings
            .driver_options
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "media" | "orientation-requested"))
            .map(|(key, value)| (format!("cups-{key}"), text(value))),
    );
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_path_follows_the_portal_rule() {
        assert_eq!(request_path(":1.42", "photocraft_prepare_7"), "/org/freedesktop/portal/desktop/request/1_42/photocraft_prepare_7");
    }

    #[test]
    fn standard_papers_get_their_pwg_and_ppd_names_and_custom_ones_their_size() {
        // A4 landscape as the engine lays it out: width > height, still A4.
        let s = settings_for(2, (841.89, 595.28), true);
        assert_eq!(s, vec![("n-copies".into(), text("2")), ("orientation".into(), text("landscape")), ("paper-format".into(), text("iso_a4"))]);
        let p = page_setup_for((841.89, 595.28), true);
        assert_eq!(p[0], ("Orientation".into(), text("landscape")));
        let Seed::Mm(w) = p[1].1 else { panic!("width is millimetres") };
        let Seed::Mm(h) = p[2].1 else { panic!("height is millimetres") };
        assert!((w - 210.0).abs() < 0.01 && (h - 297.0).abs() < 0.01, "{w} x {h}");
        assert_eq!(p[3], ("PPDName".into(), text("A4")));
        assert_eq!(settings_for(1, (612.0, 792.0), false)[2], ("paper-format".into(), text("na_letter")));
        assert_eq!(page_setup_for((612.0, 792.0), false)[3], ("PPDName".into(), text("Letter")));
        assert_eq!(settings_for(1, (288.0, 432.0), false)[2], ("paper-format".into(), text("na_index-4x6")));
        assert_eq!(settings_for(1, (459.21, 649.13), false)[2], ("paper-format".into(), text("iso_c5")));
        assert_eq!(page_setup_for((459.21, 649.13), false)[3], ("PPDName".into(), text("EnvC5")));
        // 100 x 200 mm is nobody's standard.
        let custom = settings_for(1, (283.46, 566.93), false);
        assert_eq!(&custom[2..], &[("paper-width".into(), text("100.00")), ("paper-height".into(), text("200.00"))]);
        assert_eq!(page_setup_for((283.46, 566.93), false)[3], ("Name".into(), text("custom_100x200mm")));
    }

    #[test]
    fn system_dialog_settings_seed_job_and_cups_options() {
        let settings = SystemPrintSettings {
            title: "proof".into(),
            printer: Some("Studio".into()),
            copies: 3,
            collate: false,
            duplex: Some(SystemPrintDuplex::LongEdge),
            paper: (612.0, 792.0),
            landscape: false,
            driver_options: vec![("InputSlot".into(), "Tray2".into()), ("media".into(), "ignored".into())],
            driver_settings: None,
            grayscale: false,
            raster_dpi: 300.0,
        };
        let values = system_settings(&settings);
        assert!(values.contains(&("printer".into(), text("Studio"))));
        assert!(values.contains(&("n-copies".into(), text("3"))));
        assert!(values.contains(&("collate".into(), text("false"))));
        assert!(values.contains(&("duplex".into(), text("horizontal"))));
        assert!(values.contains(&("cups-InputSlot".into(), text("Tray2"))));
        assert!(!values.iter().any(|(key, _)| key == "cups-media"));

        let mut short_edge = settings;
        short_edge.duplex = Some(SystemPrintDuplex::ShortEdge);
        assert!(system_settings(&short_edge).contains(&("duplex".into(), text("vertical"))));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn portal_response_codes_are_unsigned_and_cancellation_is_preserved() {
        assert!(interpret_response(0, std::collections::HashMap::new()).unwrap().is_some());
        assert!(interpret_response(1, std::collections::HashMap::new()).unwrap().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn app_spooler_settings_keep_job_controls() {
        let job = PrintJob {
            pdf: Vec::new(),
            printer: Some("Studio".into()),
            copies: 2,
            title: "proof".into(),
            server: None,
            paper: (841.89, 595.28),
            landscape: true,
            collate: false,
            duplex: Some(craft_print::Duplex::ShortEdge),
            options: vec![("InputSlot".into(), "Tray2".into()), ("media".into(), "ignored".into())],
        };
        let values = settings(&job);
        assert!(values.contains(&("printer".into(), text("Studio"))));
        assert!(values.contains(&("collate".into(), text("false"))));
        assert!(values.contains(&("duplex".into(), text("vertical"))));
        assert!(values.contains(&("cups-InputSlot".into(), text("Tray2"))));
        assert!(!values.iter().any(|(key, _)| key == "cups-media"));
    }
}
