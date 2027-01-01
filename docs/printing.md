# Printing

File › Print renders the flattened document onto one PDF page (paper size and orientation,
position and scale, crop and registration marks, labels, colour handling) and hands that page
to a printer. The rendering is `print_cmds.rs` in `photocraft-engine`, shared by the dialog, the
batch commands and automation (`file.print`, `file.printOneCopy`); this page is about the hand-off.

## Paper sizes

The Print dialog's named Paper entries and `file.print`'s named `paper` values use the paper table
in `print_cmds.rs` (portrait sizes in points). `file.print` also accepts a custom `[width, height]`
in points. Both produce a portrait PDF page:

| Name | Size |
|---|---|
| `letter`, `legal`, `tabloid` | 8.5 × 11, 8.5 × 14, 11 × 17 in |
| `a3`, `a4`, `a5`, `a6` | ISO A3/A4/A5/A6 |
| `4x6`, `5x7` | 4 × 6, 5 × 7 in |
| `postcard`, `double-postcard` | Japanese postcard はがき 100 × 148 mm (283.46 × 419.53 pt), 往復はがき 148 × 200 mm |
| `b5`, `b4` | JIS B5 182 × 257 mm (515.91 × 728.50 pt), JIS B4 257 × 364 mm (728.50 × 1031.81 pt) |
| `l`, `2l`, `kg` | L判 89 × 127 mm (252.28 × 360.00 pt), 2L判 127 × 178 mm, KG判 102 × 152 mm |
| `6cut`, `4cut` | 六切 203 × 254 mm (575.43 × 720.00 pt), 四切 254 × 305 mm (720.00 × 864.57 pt) |

Names are matched case-, space- and punctuation-insensitively, and the customary Japanese names
are aliases: `はがき`/`ハガキ`/`葉書`/`ポストカード`, `往復はがき`, `JIS B5`/`B5 (JIS)`, `JIS B4`/`B4 (JIS)`,
`L判`/`Lサイズ`/`L-size`, `2L判`, `KG判`, `六切`/`6切`, `四切`/`4切`. A size not in the table can be
given as points (`[width, height]`), which is what the dialog's Custom row does.

## Positioning the preview

Drag the visible image on the paper to change Top and Left. Starting a drag switches Center
off using the currently resolved layout, including Scale to Fit Media, so the image stays at
the grab point. Top/Left stay visible but disabled while Center is on, keeping the dialog and
paper stationary when a drag enables them. Position fields accept negative values in inches, centimetres or millimetres;
the stored command parameters are inches from the sheet's top-left. Manual positions are
bounded to ±10000 inches. Height, width and paper dimensions retain their positive fields.

The preview converts egui point displacement to PDF points using its paper display scale.
No extra Retina pixel factor is needed: painting and pointer input both use egui points.
Emulsion Down reverses the horizontal position change to match the mirrored output. The image
is clipped to the paper; any visible portion remains a drag target. A completely off-page image
can be recovered with Top/Left or Center. These controls affect print parameters only, and
the preview and generated PDF continue to share `print_cmds::layout`.

## Routes to the printer

| Route | When | What the user sees |
|---|---|---|
| **`craft-print`** (`lp` on CUPS, the Windows spooler) | `lp` is on the path (macOS, Linux, the Flatpak, which bundles it) and CUPS lists a printer, or on Windows | `Sent to the printer (request id is Office-42)` |
| **CUPS over IPP** (`craft_print::cups`) | No `lp` on the path and a print server answers: `CUPS_SERVER`, then `/run/cups/cups.sock`, `/var/run/cups/cups.sock`, `/private/var/run/cupsd`, then `localhost:631`, then `127.0.0.1:631`; always for a `printServer` named in the request | `Sent to the printer (job 42 on Office)` |
| **Print portal** (`org.freedesktop.portal.Print`, desktop app on Linux) | Linux only (the Flatpak included): no print server reachable or no printer set up (including when `lp` is there but CUPS lists no printer and none was named), or always with `PHOTOCRAFT_PRINT_PORTAL=1`. Elsewhere a missing route is an error | The system print dialog, seeded with the copies and paper; the outcome goes to the log |
| **Print to PDF** | `output` given (the Output field of the dialog) | The file; nothing is spooled unless `send` is true |

A route that exists but fails (an unknown printer, a job the queue refuses) is an error; only a
missing route (no `lp`, no print server, no printer) moves on to the next one. With no printer
named and no default, the only printer takes the job on the `lp` and IPP routes; Windows needs
a named or default printer.

On the IPP route a job with no printer named is also refused, not guessed, when the server's
class list or default lookup failed (the list may be partial, so one visible printer is not proof
that it is the only one) and when the server names a default that it does not list (the job is
never redirected to another printer). A server that lists no printer at all is a missing route, so
the portal takes over even if it names a default.

The IPP client is in-process, pure Rust (RFC 8010/8011: `CUPS-Get-Printers`, `CUPS-Get-Classes`,
`CUPS-Get-Default`, `Print-Job` with the PDF as the document), so no `lp` binary is needed. It
only sees queues the server has, not driverless network printers, which is why the Flatpak
bundles `lp`/`lpstat` (the manifest's `cups-client` module) and grants `--socket=cups` (the
host's CUPS socket) and `org.freedesktop.Avahi` (`lpstat -e` finds driverless printers). On a
system without CUPS, or in a sandbox without the socket, the app falls back to the print portal,
whose dialog runs outside the sandbox.

The time limits are the shared client's, and the app cannot change them: 1 s to connect, 2 s for
each discovery query (printers, classes, default) and 30 s for a whole `Print-Job` (sending the
request and the PDF, and reading the reply). Each limit covers the whole exchange, not each read or
write. A very large PDF sent over a slow link to a `printServer` can therefore end as an unknown
outcome (the job may or may not have reached the queue), and a slow remote server's listing can
time out. The previous in-app client allowed 3 s to connect, 60 s per socket read or write and
120 s for the reply.

## Which printer

The dialog's Printer field, or `"printer"` in the command, names a queue (case-insensitively; a
CUPS class counts, as with `lp -d`).
Left empty, the server's default printer is used; without a default, the only printer; with
several and no default, the error names them. With no printer at all, the portal takes over when
it is available, otherwise the error says to add one in the system settings or print to PDF.

`file.printers` lists what the print server knows: `{"printServer": "host[:port]|socket"}`
is optional and defaults to the system's CUPS; the result is
`{server, default, printers: [{name, info, state, acceptingJobs, default, class}]}`, or an empty list
with a `note` when no server answers. `"printServer"` on `file.print` sends one job to a named
server; `"dryRun": true` renders the page and reports the equivalent `lp` command without
spooling.

## Orientation (macOS and Linux with `lp`)

For a wide page the `lp` job carries `media` and `orientation-requested=4` from the resolved
page. The PDF's wide page alone does not override a queue's portrait default, and on Linux
(cups-filters 2) neither option turns the page without the other. The paper is named by its
size (`custom_210x297mm_210x297mm`), which CUPS matches to the queue's own paper, either way round,
so wide label stock is not turned. A tall page carries neither option, so
the queue's own paper choice, such as borderless, stays. A wide page prints on the plain paper.
These are per-job options. `fit-to-page=false` keeps the image at the size PhotoCraft laid out.

## Orientation (Windows)

On Windows the paper and its orientation are the driver's: the Print dialog takes them from the
printer's settings. Its Orientation buttons (Portrait, Landscape; Photoshop's Layout) turn those
settings, as Print Settings… would, and the paper and preview turn with them.
`file.print.page {"orientation": "portrait|landscape"}` does the same for scripts: it returns the
turned settings as `printerSettings`, with the page they give. A print sent to a Windows printer
whose layout is the driver's paper the other way round (a landscape layout, portrait settings)
turns the settings to the layout before printing, rather than stopping with "the driver paper or
orientation differs"; another paper is still refused.

Scale to Fit Media fills the printable area the driver reports for that page (`printable` in
`file.print.page`), so borderless paper prints edge to edge (#7782). The area turns with the
paper, and a print sent to a Windows printer reads it from the driver itself. Without a driver
page (CUPS, IPP, a PDF or a preview) it fits the paper less an 18 pt margin, as before.

## Results

`file.print` returns `sent`, `backend` (`lp`, `windows`, `ipp`, `portal`), `spooler` (where the
job went) and `pdf` (the page's path, only when `output` named one).

## Environment

| Variable | Effect |
|---|---|
| `CUPS_SERVER` | The print server, as CUPS itself reads it: `host[:port]` or a socket path |
| `PHOTOCRAFT_PRINT_PORTAL=1` | Always use the system print dialog (the portal) instead of `lp` or CUPS directly |
| `PHOTOCRAFT_PRINT_PORTAL=0` | Never use the portal; a missing print server is then an error |

## Verification

- `craft_print::cups` (craft-libs): the CUPS client's own tests, such as the wire format, HTTP
  framing, error statuses and broken replies.
- `crates/engine/src/print_cmds/tests.rs`: the paper sizes and their alternative names (the Japanese
  ones included) and the PDF pages they produce; printer resolution (requested, default, only one,
  several without a default, unknown, none); a complete `file.print` against a fake CUPS
  (printer URI, copies, job name, document format, the PDF itself) and `file.printers`;
  `lp` taking the job when it is on the path; the IPP route when it is not (a child process
  with an empty path); the app's spooler when preferred, as the fallback without a printer, and
  skipped when a server is named; print to PDF untouched.
- `apps/photocraft/src/print_portal.rs`: the request path rule and the paper/copies seeding of
  the dialog (PWG names for the standard papers, millimetres for custom sizes).
