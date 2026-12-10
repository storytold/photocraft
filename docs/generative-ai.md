# Generative AI

PhotoCraft fills a selection from a prompt (Edit › Generative Fill…) with the model the person
chose in the Craft suite's shared AI layer,
[craft-ai-integrations](https://github.com/storytold/craft-ai-integrations). The layer owns
connections, keys, which model does which job, consent records and the job log, for every Craft
app: a model set up once works in all of them. PhotoCraft owns its commands, its pixels and its
windows. This page follows the shape the maintainers asked for in issue #41 and on #2878.

Every Craft app works with no AI set up. Until a model is chosen for the catalogue's
`generative-fill` tool, Generative Fill is greyed out, the options bar has no button for it, and
nothing is contacted. The selection tools' options bar shows a Generative Fill… button once it can
run; Preferences › Integrations › Generative AI › Always show the Generative Fill… button in the
options bar (off by default) shows it before that too, and then it opens the setup.

## Setting it up

The Craft launcher's Set up AI window is where a model is set up for the whole suite. Until it
ships, PhotoCraft has a small setup of its own built from the same shared pieces: the Generative
AI window, opened by Set Up Generative AI… (in the Generative Fill dialog while the tool can't run,
on the options bar's button before setup, and on a failed fill's tag):

- **Generative AI** says whether Generative Fill can run. When it can, it names the model and
  connection and says whether it runs on this computer or online. When it can't, it shows the
  shared layer's reason as it is ("no model is chosen", "the key is missing", "this app can't run
  the chosen model yet").
- **Model for Generative Fill** lists every connected model that can do the job (the
  `image.inpaint` capability with a source picture, a mask and a prompt). Picking one makes it the
  suite's choice for the tool, as the launcher's would (`ToolDesk::choose`); a model that can't do
  the job is refused and nothing changes.
- **Connections** lists the saved connections, with where they run and what is wrong with one
  (no key saved, the key can't be read, switched off), and removes one (the choices that used it
  go with it).
- **Connect a service**: OpenAI, Black Forest Labs or Google Gemini with an API key, or a ComfyUI
  server by its address. Connect first asks the service for its models with that key (nothing from
  any document is sent), and saves the connection only when that works. The key is handed to the
  shared layer once, which keeps it in the OS keychain; it is never in PhotoCraft's preferences,
  in a dialog's fields (`ui.inspect`) or in the control channel.

Which services can fill today: at the pinned revision, the layer lists for `image.inpaint`
OpenAI's image models (GPT Image, and DALL·E 2, which takes square pictures only), Black Forest
Labs' FLUX.1 Fill [pro] and Google Gemini's image models (with an AI Studio key for the Gemini
API, not Vertex). Gemini takes no mask: it is shown the selection as a second picture with an
instruction, so it may change the picture outside it; PhotoCraft keeps only the selected part of
what comes back. A ComfyUI connection offers whatever inpainting workflows were imported into the
layer's workflow library, and an OpenAI-compatible server the inpainting models declared for it in
the launcher. PhotoCraft asks OpenAI for quality "high"; left to choose, it returned soft fills.

The shared folder (connections, consent, history) is the layer's: `CRAFT_AI_DIR` moves it, which
is what tests do so they never touch a person's real settings.

## Using it

1. Make a selection, then Edit › Generative Fill… (or the selection tools' Generative Fill…
   button, shown while the tool can run, or before that when Preferences › Integrations › Always
   show the Generative Fill… button is on, when it opens the setup). Describe what to put there, or leave the prompt
   empty to continue the surrounding picture through the selection, which removes what was
   there. The dialog says which model is used and whether it runs online, and before anything
   starts, how many variations Generate makes and as how many requests to which connection
   ("Makes 3 variations: 3 separate requests to OpenAI."; three for each area filled on its own)
   and how the connection says they are paid for (billed by the service per request, a
   subscription's allowance, free, or check the service's terms: the shared layer records how a
   connection is billed, never a price). Its button says the number too (Generate 3).
2. If the model runs off this computer and nothing on file covers it, PhotoCraft asks first (see
   [Consent](#consent)). Nothing is sent until the person agrees.
3. Three variations come back, as in Photoshop. They land in one generative layer named after the
   prompt, above the active layer, showing the first and keeping all of them. Its mask is the
   selection grown by 10 px on each side, and its pixels reach further, about 0.31 of the
   selection's longer side past each edge (measured in the reference application: a 100 × 100 px
   selection gives a 120 × 120 px mask and 162 × 162 px of content). Nothing under it changes; one
   undo removes it. The three are separate requests, sent
   side by side; if some fail and others succeed, the successes are kept.
4. With the generative layer active, Properties › Variations shows a thumbnail per variation,
   the prompt and Generate. Click a thumbnail and the layer shows that variation
   (`layer.generative.selectVariation`, one undo step). Generate sends the same picture, mask,
   prompt and any reference pictures again and adds three more, the first of them showing
   (`layer.generative.more`), also one undo step.

Fills don't wait for each other, and nothing waits for them. Press Generate and the selection is
let go: select the next thing and start another while the first generates. Each fill in progress
shows on the canvas (its area under a moving shimmer, with a tag: generating, waiting its turn,
waiting for your OK, or failed; the time taken; Cancel, Retry, Review…). The status bar's job
readout leaves them to their tags, and Esc doesn't stop them. At most 5 fills talk to the service at once; the
rest wait their turn. A request the service turns down for its rate limit is started again after
a pause (what the service asked for, else 4, 8 and 16 s). The result lands where it was started,
on its own document, without becoming the active layer; it is dropped if the canvas changed size
meanwhile or the document was closed. Cancel stops a fill's jobs at the service where it can.

**Several objects at once.** Select them together and the dialog offers *Fill each of the n
separate areas on its own* (on by default, up to 16 areas): each area becomes its own fill and
layer, generated side by side, from one prompt. One consent answer covers all of them.

The variations live in the layer itself (`Layer::generative`: the prompt, every variation and the
one shown), so undo, duplicate and PhotoCraft's own format keep them, and a reopened file's layer
still switches variations and Generates more (rendering what it sends again, since what a fill
sent is kept in the session only). A PSD gets the layer as the pixel layer it shows: the other
variations aren't written.

## What is sent, and where

Only when a fill or Generate More runs, only to the connection of the chosen model, once per
variation (three requests by default; a metered service bills each one):

- **The picture around the selection**: the selection's bounds plus a margin of context (the
  selection's longer side on every side, 64 to 2048 px), grown toward the nearest common output shape
  (square, 3:2 or 2:3, so a model that returns one of those isn't stretched) and kept inside the
  canvas, rendered from all visible layers in sRGB and scaled to at most 2048 px on the long side.
  The selected area itself is replaced by a dimmed soft blur of the colours around it: the model
  never sees the replaced content in this picture, as Photoshop's fill doesn't, so it can't paint
  it back. (A reference picture is sent as given, so one that shows that content does show it to
  the model.) Every pixel the selection touches, even faintly along a feathered edge, is replaced
  whole, and only unselected pixels feed the blur; the feather lives in the mask alone.
- **The selection's shape**: a PNG the size of that picture, transparent (and white) where the
  fill goes, opaque black where the picture is kept, partly transparent along a feathered edge.
  Transparent-means-edit is the convention mask-based image models read (OpenAI's image edits,
  ComfyUI's image loader).
- **The prompt**. An empty prompt removes what the selection holds, as in the reference
  application: most models get a fixed instruction to fill the area with the background behind it
  (`CONTINUE_PROMPT`). FLUX Fill doesn't follow instructions but paints what its prompt describes,
  so it is sent a short description of empty background instead (`genai::blank_description`).
- **Reference pictures**, only when the fill was given some. There is no picker in the app yet:
  they come only from `references` on `edit.generativeFill` (up to 4 PNG, JPEG or WebP pictures
  of at most 10 MB, 8192 px a side and 40 million pixels). Each is decoded, scaled to at most
  2048 px on the long side and sent as a
  new sRGB PNG of its pixels alone, so no location, camera or other metadata leaves the computer.
  An embedded colour profile is not applied yet: the pixels are read as sRGB, so a wide-gamut
  picture can reach the model a little duller than it looks in a colour-managed viewer. The
  session's journal, and so a recorded action, keeps only how many pictures a fill had. They follow the
  source, mask and prompt, in the order given, and the consent prompt lists each one with its
  size. A model that takes none, or fewer, refuses the fill before anything is sent.

Where it goes is the connection's address (`https://api.openai.com`, say), or nowhere off the
computer for a model that runs on it. The shared layer reads the key only when a job starts, from
the OS keychain, and sends it to that address and nowhere else. Its job log records which app,
which connection, what kind of data and how long, never the prompt's text.

Each returned picture is first lined up with the area sent. One the area's shape (within 2 %)
is scaled to it. One of another shape is never just stretched: its centre cut to the area's
shape, and the whole of it scaled, are each compared with the picture around the selection, and
the one that lines up is used (a model that added to the sides, or one that resized what it was
sent); when neither lines up, that variation is refused with the sizes in the message, like a
variation that failed at the service, and the fill fails only if none is left.

The result is then colour-matched to the photo around the selection (models relight what they
redraw: a tone curve fitted outside the selection is undone, and what is left at the edge is
carried smoothly inward), scaled back into the area, and composited only inside the selection
through the layer's mask. Matching is skipped when the picture around the selection came back
too different (a mean difference over 0.25: reframed or restyled) or too little of the area lies
outside the selection. Skipping is never silent: the status line says how many variations it
skipped when a fill lands, Properties › Variations says so under the variation showing (and when
its picture was cut to its centre or scaled to line up), and the command's result has
`matching`, one `{framing, colour}` per variation.

## Consent

Before the first request to a connection off this computer, PhotoCraft shows its own prompt:
where it goes (the destination and the connection and model), and what is sent, each item with
its kind and size. The person answers with one of the four choices every Craft app offers: only
this time, for an hour, for a day, or until they turn it off. Send starts the fills; Don't Send
discards them, and nothing of them was sent.

Only the longer answers are remembered, in PhotoCraft's own consent file kept by the shared
layer (`client.consent_file()`, per app, so a yes in another app never covers PhotoCraft). "Only
this time" leaves nothing on disk and covers that fill's requests only; the next fill asks again.
The layer enforces it too: it refuses to start a job its consent record doesn't cover. PhotoCraft
adds no second "are you sure".

Automation can't do any of this on the person's behalf: the commands that send pixels
(`edit.generativeFill`, `layer.generative.more`, `.retry` and `.agree`) are refused to the control
channel, MCP and actions, and confirming the prompt or the consent dialog through the control
channel is judged as those commands. Agents can look (`layer.generative.fills`), flip variations
and discard fills. Save Fill Diagnostics (`layer.generative.saveDiagnostics`) is refused to them
too: it writes the pictures a fill sent and got back, and must not be a way to copy document
pixels out.

## Diagnostics

A fill that came back wrong can be looked at as it was before anyone adjusts prompts or blending:
**Save Fill Diagnostics…** (the button under Properties › Variations, or
`layer.generative.saveDiagnostics` with `fill` for a failed fill) asks for a folder
and writes a new folder there with

- `crop.png`: the area as rendered from the visible layers in sRGB at the request size, before
  the selection was cleared (this is not sent);
- `source.png`, `mask.png`, `prompt.txt`: exactly what was sent (for an empty prompt, the fixed
  instruction; a FLUX model was sent `genai::blank_description`'s words instead);
- `reference-N.png`: each reference picture exactly as sent, when the fill had any;
- `returned-N.png` (or `.jpg`, `.webp`): each picture exactly as the service returned it;
- `composite-N.png`: each placed variation shown alone, over the area, from the document as it is
  now;
- `summary.json`: model, connection, destination, area and request size, each returned picture's
  size, how it was lined up (or why it was refused), and whether colour matching ran or why it was
  skipped.

PhotoCraft sends the prompt; the service's adapter in the shared AI layer may wrap it in an
instruction of its own (Gemini's does), which PhotoCraft never sees. The summary says so rather
than guess at it.

Nothing is logged or written without being asked. The capture is kept in memory for the session
only: for the last 8 fills that landed (Generate More counts as one) and for a failed fill until it
is retried or discarded. A generative layer that was undone or deleted no longer offers it. The
web build doesn't offer it.

## When it can't run, and errors

The shared layer is asked whether the tool can run each time it is about to be used (menu
enablement, the dialog, the options bar), not once at start-up, since the person may change
their choice in another Craft app meanwhile (PhotoCraft reuses an answer for about a second, so
drawing the menus doesn't read the settings every frame, and reads it again on a worker thread,
since the read reaches the keychain, which can block while an unlock prompt is open; only with no
answer yet, or right after a change made in PhotoCraft's own setup, is it read on the spot). When it can't, the menu item is greyed,
the reason is the layer's own sentence, and Set Up Generative AI… is where to fix it.

A fill that fails keeps its tag until Retry (sent again as it was started, with the model
chosen now) or Discard, run from a script or the CLI as well as in the background. At most 8 fills
wait at once (failed, or for the person's agreement), since each keeps what it sends in memory: a
new fill is refused until one is retried, sent or discarded. Messages are the layer's, which name the connection and never hold a
key: a refused key or a model this app can't run offers the setup; a busy service says "try again
shortly" (after PhotoCraft's own retries); quota, network and service errors show the message; a
cancelled fill shows nothing.

## Commands

| Id | Does |
|---|---|
| `edit.generativeFill` | `{prompt?, variations: 1..4 = 3, area?, references?}` fills the selection (or one of its separate areas) |
| `layer.generative.selectVariation` | `{index, layer?}` makes a generative layer show one of its variations |
| `layer.generative.more` | `{count: 1..4 = 3, layer?}` more variations of a generative layer |
| `layer.generative.agree` | `{fill, term}` the person agreed to send a fill waiting for consent |
| `layer.generative.retry` | `{fill}` sends a failed fill again |
| `layer.generative.discard` | `{fill}` or `{fills: [...]}` stops or forgets fills |
| `layer.generative.fills` | lists fills in progress (`queued`, `running`, `consent`, `failed`) and whether the tool can run |
| `layer.generative.areas` | the selection's separate areas |
| `layer.generative.saveDiagnostics` | `{folder, layer?}` or `{folder, fill}` writes what a fill sent and got back (see [Diagnostics](#diagnostics)); the person's only |

## For developers

- **The seam.** `photocraft_engine::genai` defines `GenerativeAi` (status, plan, setup, connect,
  disconnect, choose), `FillPlan` (disclosure, needs consent, agree, start) and `FillJob` (poll,
  cancel). The engine and the UI use only these, so they still build for wasm and never open a
  socket. The desktop app implements them in `apps/photocraft/src/genai.rs` with
  `AiClient::standard(AppId::new("photocraft"))`, the catalogue's `generative-fill` role
  (`craft_ai_features::builtin()`), `ConnectionManager` and `ToolDesk`. The craft-ai crates are
  pinned to one storytold/craft-ai-integrations revision in the workspace `Cargo.toml` and used
  only by the desktop app.
- **Jobs.** A fill's work runs on the engine's job system without locking the document
  (`jobs::run_on`): prepare the picture and mask, plan, check consent, take a turn, start one job
  per variation, poll them together, cancel them if the engine job is cancelled, then place the
  results in one undo step.
- **Tests with no network.** Engine and UI tests use a stand-in `GenerativeAi`
  (`crates/engine/src/cmd/genai_cmds/tests.rs`, `crates/ui-egui/src/genai_ui/tests.rs`). The
  desktop link is tested against the real shared client in a temporary folder with an in-memory
  key store and a scripted adapter on a `ProviderFactory` (`apps/photocraft/src/genai/tests.rs`,
  the craft-ai-integrations adopting-scene pattern): Ready and Unavailable, consent refused and
  agreed (only remembered terms written), a whole fill as one undo step composited inside the
  mask, cancel, error mapping, setup, and a new connection's key staying out of the settings file.

What the earlier provider-based branch had that this one doesn't: its own Gemini backend, HTTPS
transport and keychain code (the shared layer does that now), and the Edit selection mode with
reference images. Reference pictures have since come back through the shared layer: the
`generative-fill` tool takes optional `reference` inputs (storytold/craft-ai-integrations#165),
and `references` on `edit.generativeFill` sends them (#10940). The Edit selection mode is still
to come.
