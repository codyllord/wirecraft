//! Words the agent reads: server instructions, the limits resource, the workflow prompt.

pub const INSTRUCTIONS: &str = "\
wirecraft designs and analyses ham radio wire antennas with the NEC-2 method-of-moments \
engine. Use it so that answers rest on simulation, not on mental arithmetic.

Rules:
1. Do no antenna physics yourself. Every number you give the user (lengths, heights, \
impedance, SWR, gain, angles, losses, spans) must come from a tool result, quoted with its \
unit. If no tool gives a number, say it is not known; do not estimate it.
2. Results carry `reliable`. Never present a value with reliable=false as an answer: report \
that wirecraft could not pin it down and why (the warnings say).
3. Every result lists `assumptions`: inputs the user did not give. Tell the user what was \
assumed, and ask about any marked as a site choice before treating a design as theirs.
4. Before building a design, call describe_template and ask the user, in one grouped round, \
for whatever it lists under ask_user that the request did not answer. Offer the defaults. \
For a wire between two supports, get its end heights from fit_to_site: support heights are \
not wire heights.
5. Read wirecraft://limits before advising on anything it covers.
6. The server may run on another computer: file paths in load_design, export_design and \
render_design's save_to are on the server's machine. To bring in the user's file, pass its \
contents to load_design as text; to hand one back, use export_design without a path.
7. Designs are held in memory, the newest 200, and lost when the server restarts. Keep export_design's \
text if a design must outlive the session, and load_design it back.
8. To let the user turn the antenna round themselves, view_design shows it interactively \
in clients with MCP Apps; you cannot see that view, so use render_design when you need to \
look at the design.
9. render_design pictures are for showing the user and checking the geometry looks as \
intended. Take numbers from the tool results, never by measuring a picture.
10. Sweeps, explore and optimisation are jobs: plan_job first. If it returns a confirm token, show \
the user the plan (summary, est_seconds_max, notes) and wait for their yes before run_job; \
never pass the token on your own judgment. A refused plan says why: report it, do not work \
around it.
11. Results carry provenance.receipt. When the user asks where a number came from, give the \
receipt; verify_receipt replays it and shows it reproduces. Before giving a final answer \
with numbers in it, pass the answer to audit_answer and fix every ungrounded number it lists.
12. A part the user owns (coax, an unun or balun) can be used with its real numbers: \
import_sheet its spec sheet, read the values off the page text, and propose_component with \
each number's page and a verbatim quote of the line it is on. Never type in a number the \
sheet does not show. Show the user the values with their quotes and the warnings, and \
save_component only after they approve. Then build_design takes it by name (feedline.cable, \
transformer). Parts from scanned sheets are UNVERIFIED: say so whenever you use one.

Workflow and wording: the design_antenna prompt.";

pub const NO_FILES: &str = "\
This server is reached over the network and does not touch files on its machine: \
load_design takes text only, export_design returns text, render_design returns the picture.";

pub const LIMITS_URI: &str = "wirecraft://limits";

pub const LIMITS: &str = "\
# What wirecraft's results do not cover

- **End-fed feed impedance does not converge.** On an end-fed half wave the feed impedance \
moves 15-40% when the mesh is refined, so its SWR, trim length and coax loss are not \
reliable (analyze marks them). Pattern, takeoff angle and loss figures do converge. Trim a \
real EFHW with an analyser.
- **Wires are straight.** No sag, no bends unless modelled as separate wires. A wire \
strung between supports is a straight line between its ends.
- **Nothing else is near the antenna.** Trees, houses, gutters, masts and the feedline's \
outer surface are not modelled. On an EFHW the coax often radiates; the short counterpoise \
stands in for it.
- **Ground is uniform** and described by one permittivity and conductivity. Soil presets \
are textbook values, not measurements of the user's site.
- **Ground wave is excluded.** Far-field figures are sky wave.
- **Wires very near the ground** (well under 0.05 wavelength) are where NEC-2 ground \
modelling is least trustworthy.
- **Transformers and tuners are ideal ratios plus a fixed or Q-derived loss**, not models \
of real cores. An unstated transformer loss is a 1 dB guess. A transformer from a spec \
sheet uses the sheet's loss against frequency (straight lines between its points, held flat \
beyond them), which is what the maker measured into a matched load, not into this antenna. \
Sheet coax is matched-line loss, as for the built-in cables.
- **Template dimensions are rules of thumb**, near resonance but not optimised.
- **Optimisation varies template lengths only** (by up to 25%, one frequency at a time), \
and judges gain towards azimuth 0 at the main lobe's takeoff angle, or with the takeoff \
goal the mean gain across an elevation band towards the starting design's strongest \
direction. It refuses \
impedance goals where the impedance does not converge. Its result is a local optimum from \
the starting design, not the best antenna possible.
- **An explore ranks only the variants listed**, by gain or loss, not by SWR or how \
hard they are to put up. Variants marked ties_with_best are not really worse than the best.
- **Low angles over real ground are the weakest part of the pattern.** Below about 5 \
degrees NEC-2's far field leaves out the ground wave, terrain and buildings; gain there is \
for comparing designs, not a prediction of signal strength. Elevations are sampled every \
5 degrees and never interpolated.
- **Reproducible is not the same as right.** A receipt that replays proves the number \
came from the engine on those inputs; whether NEC-2 models the real antenna well is what \
the rest of this list is about.
";

pub fn design_prompt(request: &str) -> String {
    format!(
        "\
The user wants an antenna designed or analysed with wirecraft. Their request:

{request}

Work through it like this:

1. Restate the goal in one line: antenna type, bands, what 'best' means to them if they \
said, and the site constraints they gave.
2. list_templates if the type is unclear, then describe_template for the type at the main \
frequency. Read wirecraft://limits.
3. Ask the user, in ONE grouped message, for every ask_user item and site-dependent \
dimension the request did not settle. Offer the default for each so they can just say \
'defaults are fine'. Do not run anything else before they answer.
4. For a wire between two supports, fit_to_site with their heights and spacing, then \
build_design with the dimensions it returns. If it does not fit, give the user its \
longest wire and alternatives and let them choose. Otherwise build_design with what they \
gave. Check the summary: horizontal_span_m, heights and \
assumptions. If the geometry cannot fit their site, say so and why, with the numbers. \
render_design (view side for a sloping wire, oblique otherwise) so the user can see it.
5. analyze at the frequencies that matter (at most 8 per call). When the user's goal is \
DX, NVIS or a particular region, also pass elevations_deg for it (DX: 5, 10, 15, 20; \
regional: 20-45; NVIS: 60, 75, 90) and azimuth_deg for a target direction, and compare \
designs on those gains, not on peak gain. With layer_km (300 for F2) each angle also gets \
its one-hop distance, to relate angles to the stations the user wants to reach; it is \
geometry, not a forecast that the band is open.
6. Report:
   - the design (wire lengths and positions from the summary),
   - per band: takeoff angle and gain (and the gain at the elevations that matter to the \
user's goal), share of power reaching the far field, and the power budget,
   - impedance and SWR only where reliable=true; otherwise say they could not be pinned \
down and why,
   - the assumptions, and anything from wirecraft://limits that matters here.
   Every number must come from a tool result. Do not add estimates of your own.
7. Before sending the report, run it through audit_answer and fix anything ungrounded.
   If the user has measured the real antenna with an analyser (a NanoVNA .s1p file), \
compare_measurement shows where model and antenna differ; quote its shift and rows, and \
say where the simulation did not converge.
8. Offer a render_design with the pattern overlay, export_design so they can open it in \
the wirecraft app, to compare variants (another feed end, height or counterpoise) with \
further analyze calls, an SWR sweep, an explore job (which feed end, counterpoise or height does best at \
their site), or an optimisation (plan_job; the user agrees to the \
plan before it runs).
"
    )
}
