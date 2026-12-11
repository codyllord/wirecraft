//! antenna: headless front end. Reads a TOML project file or a NEC .nec deck, prints to
//! stdout, errors to stderr.
//! Exit 0 ok, 1 failed (including a model with errors), 2 bad usage.

mod commands;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "wirecraft",
    version,
    about = "Analyse a wire antenna with NEC-2"
)]
struct Cli {
    /// NEC-2 engine to run [default: $WIRECRAFT_NEC_ENGINE, nec2++ beside this program, or the pinned necpp]
    #[arg(long, global = true)]
    engine: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the geometry and run the average gain test
    Check {
        file: PathBuf,
        #[arg(long = "freq", required = true, value_name = "MHZ")]
        freqs: Vec<f64>,
    },
    /// Impedance, SWR, pattern peak and power budget, with a convergence check
    Run {
        file: PathBuf,
        #[arg(long = "freq", required = true, value_name = "MHZ")]
        freqs: Vec<f64>,
        /// Transmitter power for the budget
        #[arg(long, value_name = "WATTS", default_value_t = 100.0, value_parser = watts)]
        power: f64,
    },
    /// Impedance and SWR across a frequency range
    Sweep {
        file: PathBuf,
        #[arg(long, value_name = "MHZ")]
        start: f64,
        #[arg(long, value_name = "MHZ")]
        stop: f64,
        #[arg(long, value_name = "MHZ")]
        step: f64,
        #[arg(long)]
        csv: bool,
    },
    /// Read an analyser sweep (.s1p, e.g. from NanoVNA-Saver) and, given a project, compare
    /// it with the simulation of the same range
    Vna {
        /// Touchstone one-port file
        sweep: PathBuf,
        /// Project or .nec deck to compare with
        file: Option<PathBuf>,
        /// Where the analyser was connected
        #[arg(long, value_enum, default_value_t = At::Antenna)]
        at: At,
    },
    /// Print the NEC deck for use in other tools
    Deck {
        file: PathBuf,
        #[arg(long, value_name = "MHZ")]
        freq: f64,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum At {
    /// The 50 ohm side of the transformer, or the antenna's feed if there is none
    Antenna,
    /// The radio end of the coax in the project
    Radio,
}

fn watts(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(w) if w.is_finite() && w > 0.0 => Ok(w),
        _ => Err("power must be a positive number of watts".into()),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let engine = cli.engine.unwrap_or_else(nec::default_engine);
    let out = &mut std::io::stdout().lock();
    let done = match cli.command {
        Command::Check { file, freqs } => commands::check(out, &engine, &file, &freqs),
        Command::Run { file, freqs, power } => commands::run(out, &engine, &file, &freqs, power),
        Command::Sweep {
            file,
            start,
            stop,
            step,
            csv,
        } => {
            // a bad range is a usage error (exit 2), like any other bad argument
            let sweep = commands::sweep_of((start, stop, step))
                .unwrap_or_else(|why| Cli::command().error(ErrorKind::ValueValidation, why).exit());
            commands::sweep(out, &engine, &file, sweep, csv)
        }
        Command::Deck { file, freq } => commands::deck(out, &file, freq),
        Command::Vna { sweep, file, at } => {
            let at = match at {
                At::Antenna => model::MeasuredAt::Antenna,
                At::Radio => model::MeasuredAt::Radio,
            };
            commands::vna(out, &engine, &sweep, file.as_deref(), at)
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        // the reader went away (e.g. `| head`): not a failure
        Err(e) if is_broken_pipe(e.as_ref()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("antenna: {e}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(e: &(dyn std::error::Error + 'static)) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
}
