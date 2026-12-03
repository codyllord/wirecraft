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
for whatever it lists under ask_user that the request did not answer. Offer the defaults.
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
of real cores. An unstated transformer loss is a 1 dB guess.
- **Template dimensions are rules of thumb**, near resonance but not optimised.
- **Optimisation is not available through this server yet.**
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
4. build_design with what they gave. Check the summary: horizontal_span_m, heights and \
assumptions. If the geometry cannot fit their site, say so and why, with the numbers. \
render_design (view side for a sloping wire, oblique otherwise) so the user can see it.
5. analyze at the frequencies that matter (at most 8 per call).
6. Report:
   - the design (wire lengths and positions from the summary),
   - per band: takeoff angle and gain, share of power reaching the far field, and the \
power budget,
   - impedance and SWR only where reliable=true; otherwise say they could not be pinned \
down and why,
   - the assumptions, and anything from wirecraft://limits that matters here.
   Every number must come from a tool result. Do not add estimates of your own.
7. Offer a render_design with the pattern overlay, export_design so they can open it in \
the wirecraft app, and to compare variants (another feed end, height or counterpoise) with further analyze calls.
"
    )
}
