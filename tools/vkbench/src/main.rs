//! Draws the same frames on any Vulkan driver, and compares times and pictures
//! (`docs/own-vulkan-plan.md`).
//!
//! `vkbench --driver NAME=MANIFEST.json [--driver ...] [--rows a,b] [--loops N] [--rounds N]
//! [--pictures DIR] [--json FILE]`
//!
//! It starts itself once for each driver and round, with `VK_DRIVER_FILES` set, one at a time and
//! in turning order. Every picture is compared with the first driver's. A run beside a busy GPU is
//! repeated. The loader is `libvulkan.1.dylib`, or what `VKBENCH_LOADER` names.
//!
//! A row's time depends on the rows drawn before it in the same run: on KosmicKrisp the frame of
//! 2,000 draws takes 1.1 ms alone and 0.8 ms after the rows before it. Compare times only between
//! runs of the same `--rows`.

mod json;
mod loader;
mod report;
mod scene;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use json::Json;
use report::{RowResult, Times};
use scene::{Row, Scene, HEIGHT, WIDTH};

const USAGE: &str = "vkbench --driver NAME=MANIFEST.json [--driver ...] [--rows a,b] [--loops N] [--rounds N]
        [--max-gpu PERCENT] [--pictures DIR] [--json FILE]";

/// Runs of one driver in one round before a loaded one is taken after all.
const TRIES: u32 = 6;

#[derive(Debug, PartialEq)]
struct Options {
    drivers: Vec<(String, PathBuf)>,
    rows: Vec<Row>,
    loops: Option<usize>,
    rounds: usize,
    /// The most the GPU may be in use before and after a run, in percent.
    max_gpu: u32,
    pictures: Option<PathBuf>,
    json: Option<PathBuf>,
    /// Set in the program that draws: where it leaves its pictures.
    child: Option<PathBuf>,
}

fn options(arguments: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        drivers: Vec::new(),
        rows: Row::ALL.to_vec(),
        loops: None,
        rounds: 1,
        max_gpu: 30,
        pictures: None,
        json: None,
        child: None,
    };
    let mut arguments = arguments.into_iter();
    while let Some(flag) = arguments.next() {
        let value = arguments.next().ok_or_else(|| format!("{flag} wants a value"))?;
        let count = || value.parse().ok().filter(|&n| n > 0).ok_or_else(|| format!("{flag} wants a number above 0"));
        match flag.as_str() {
            "--driver" => {
                let (name, manifest) = value.split_once('=').ok_or("--driver wants NAME=MANIFEST.json")?;
                let good = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
                if name.is_empty() || !name.chars().all(good) {
                    return Err(format!("the name of a driver is made of letters, digits, `-`, `_`, `.`: {name:?}"));
                }
                if options.drivers.iter().any(|(other, _)| other == name) {
                    return Err(format!("two drivers named {name}"));
                }
                options.drivers.push((name.into(), manifest.into()));
            }
            "--rows" => {
                let row = |name| Row::from_name(name).ok_or_else(|| format!("no row {name:?}"));
                options.rows = value.split(',').map(row).collect::<Result<_, _>>()?;
            }
            "--loops" => options.loops = Some(count()?),
            "--rounds" => options.rounds = count()?,
            "--max-gpu" => options.max_gpu = value.parse().map_err(|_| "--max-gpu wants a percentage")?,
            "--pictures" => options.pictures = Some(value.into()),
            "--json" => options.json = Some(value.into()),
            "--child" => options.child = Some(value.into()),
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    if options.child.is_none() && options.drivers.is_empty() {
        return Err("no --driver".into());
    }
    Ok(options)
}

/// The program that draws, on the one driver the loader was given. It says what it saw in lines.
fn child(options: &Options, directory: &Path) -> Result<(), String> {
    let entry = loader::open()?;
    let mut scene = Scene::new(&entry)?;
    println!("device {} {} {}", scene.driver_version, scene.api_version, scene.device_name);
    scene.prepare(&options.rows)?;
    for &row in &options.rows {
        let loops = options.loops.unwrap_or(row.loops());
        let (records, wholes) = scene.time(row, loops)?;
        let result = RowResult { name: row.name(), loops, record: Times::of(records), whole: Times::of(wholes) };
        println!("{}", result.line());
        if row.draws_something() {
            let file = directory.join(format!("{}.raw", row.name()));
            std::fs::write(&file, scene.picture(row)?).map_err(|error| format!("{}: {error}", file.display()))?;
        }
    }
    Ok(())
}

/// How busy the GPU says it is, in percent; `None` when it says nothing.
fn gpu_use() -> Option<u32> {
    let output = Command::new("/usr/sbin/ioreg").args(["-r", "-d", "1", "-c", "IOAccelerator"]).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let after = text.split_once("\"Device Utilization %\"=")?.1;
    after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// How busy the GPU is in a second in which this bench draws nothing. The figure is a mean over
/// the time since it was last read, so it is read once to start that second: else the run just
/// ended is in it, and every run looks like one beside a busy GPU.
fn gpu_use_of_a_second() -> Option<u32> {
    gpu_use();
    std::thread::sleep(Duration::from_secs(1));
    gpu_use()
}

/// The load of the last minute.
fn load() -> Option<f64> {
    let mut load = [0.0; 1];
    // SAFETY: room for the one number asked for.
    (unsafe { libc::getloadavg(load.as_mut_ptr(), 1) } == 1).then_some(load[0])
}

/// What one run of one driver said.
struct Run {
    round: usize,
    device: String,
    driver_version: u32,
    api_version: u32,
    gpu_before: Option<u32>,
    gpu_after: Option<u32>,
    load: Option<f64>,
    /// The GPU was busy and there were no tries left.
    loaded: bool,
    /// The runs that were thrown away for a busy GPU before this one was kept.
    dropped: u32,
    rows: Vec<RowResult>,
    pictures: HashMap<String, Vec<u8>>,
}

fn start(options: &Options, manifest: &Path, directory: &Path) -> Result<Run, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let rows: Vec<_> = options.rows.iter().map(|row| row.name()).collect();
    let mut command = Command::new(program);
    command.arg("--child").arg(directory).arg("--rows").arg(rows.join(","));
    if let Some(loops) = options.loops {
        command.arg("--loops").arg(loops.to_string());
    }
    command.env("VK_DRIVER_FILES", manifest).env_remove("VK_ICD_FILENAMES").env_remove("VK_ADD_DRIVER_FILES");
    let output = command.stderr(std::process::Stdio::inherit()).output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("the run ended with {}", output.status));
    }
    let mut run = Run {
        round: 0,
        device: String::new(),
        driver_version: 0,
        api_version: 0,
        gpu_before: None,
        gpu_after: None,
        load: None,
        loaded: false,
        dropped: 0,
        rows: Vec::new(),
        pictures: HashMap::new(),
    };
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(row) = RowResult::parse(line) {
            run.rows.push(row);
        } else if let Some(device) = line.strip_prefix("device ") {
            let mut words = device.splitn(3, ' ');
            run.driver_version = words.next().and_then(|word| word.parse().ok()).unwrap_or(0);
            run.api_version = words.next().and_then(|word| word.parse().ok()).unwrap_or(0);
            run.device = words.next().unwrap_or_default().into();
        }
    }
    for row in options.rows.iter().filter(|row| row.draws_something()) {
        let file = directory.join(format!("{}.raw", row.name()));
        let picture = std::fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        std::fs::remove_file(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        run.pictures.insert(row.name(), picture);
    }
    if run.rows.len() != options.rows.len() {
        return Err("the run did not say all its rows".into());
    }
    Ok(run)
}

/// A run that is repeated while something else keeps the GPU busy, as `measure.sh` does.
fn quiet_run(options: &Options, manifest: &Path, directory: &Path) -> Result<Run, String> {
    let mut tries = 0;
    loop {
        tries += 1;
        let before = gpu_use_of_a_second();
        let mut run = start(options, manifest, directory)?;
        let after = gpu_use_of_a_second();
        (run.gpu_before, run.gpu_after, run.load) = (before, after, load());
        run.loaded = before.max(after).is_some_and(|used| used > options.max_gpu);
        if !run.loaded || tries == TRIES {
            run.dropped = tries - 1;
            return Ok(run);
        }
        eprintln!("  the GPU was busy ({before:?} before, {after:?} after): once more");
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// The drivers' turns in a round: each is once first.
fn order(drivers: usize, round: usize) -> impl Iterator<Item = usize> {
    (0..drivers).map(move |i| (i + round) % drivers)
}

fn times(times: Times) -> Json {
    Json::object([
        ("median", Json::Number(times.median)),
        ("p10", Json::Number(times.p10)),
        ("p90", Json::Number(times.p90)),
    ])
}

fn optional(value: Option<u32>) -> Json {
    value.map_or(Json::Null, |value| Json::Count(value.into()))
}

/// The pictures of a driver that are not the first driver's: how many pixels, by row.
type Differences = HashMap<String, u64>;

/// The figures of one driver over all its runs.
fn driver_json(name: &str, runs: &[Run], differences: &Differences, rows: &[Row]) -> Json {
    let summary = rows.iter().map(|row| {
        let name = row.name();
        let found: Vec<&RowResult> =
            runs.iter().filter_map(|run| run.rows.iter().find(|result| result.name == name)).collect();
        let record: Vec<Times> = found.iter().map(|row| row.record).collect();
        let whole: Vec<Times> = found.iter().map(|row| row.whole).collect();
        let medians: Vec<f64> = whole.iter().map(|times| times.median).collect();
        let picture = runs.first().and_then(|run| run.pictures.get(&name)).map_or(Json::Null, |picture| {
            Json::object([
                ("hash", Json::text(format!("{:016x}", report::hash(picture)))),
                ("lit", Json::Count(report::lit(picture))),
                ("differing_pixels", Json::Count(differences.get(&name).copied().unwrap_or(0))),
            ])
        });
        let json = Json::object([
            ("loops", Json::Count(found.first().map_or(0, |row| row.loops as u64))),
            ("record_ms", times(Times::middle(&record))),
            ("whole_ms", times(Times::middle(&whole))),
            ("whole_median_least", Json::Number(medians.iter().copied().fold(f64::NAN, f64::min))),
            ("whole_median_most", Json::Number(medians.iter().copied().fold(f64::NAN, f64::max))),
            ("picture", picture),
        ]);
        (name, json)
    });
    let runs_json = runs.iter().map(|run| {
        let rows = run.rows.iter().map(|row| {
            let json = Json::object([("record_ms", times(row.record)), ("whole_ms", times(row.whole))]);
            (row.name.clone(), json)
        });
        Json::object([
            ("round", Json::Count(run.round as u64)),
            ("gpu_before", optional(run.gpu_before)),
            ("gpu_after", optional(run.gpu_after)),
            ("load", run.load.map_or(Json::Null, Json::Number)),
            ("gpu_loaded", Json::Bool(run.loaded)),
            ("dropped", Json::Count(run.dropped.into())),
            ("rows", Json::Object(rows.collect())),
        ])
    });
    let first = runs.first();
    Json::object([
        ("name", Json::text(name)),
        ("device", Json::text(first.map_or("", |run| &run.device))),
        ("driver_version", Json::Count(first.map_or(0, |run| run.driver_version.into()))),
        ("api_version", Json::Count(first.map_or(0, |run| run.api_version.into()))),
        ("rows", Json::Object(summary.collect())),
        ("runs", Json::List(runs_json.collect())),
    ])
}

/// Returns whether every picture was the first driver's.
fn parent(options: &Options) -> Result<bool, String> {
    let manifests = options.drivers.iter().map(|(name, manifest)| {
        std::fs::canonicalize(manifest).map_err(|error| format!("{name}: {}: {error}", manifest.display()))
    });
    let manifests = manifests.collect::<Result<Vec<_>, _>>()?;
    if let Some(directory) = &options.pictures {
        std::fs::create_dir_all(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    }
    let scratch = std::env::temp_dir().join(format!("vkbench-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|error| format!("{}: {error}", scratch.display()))?;
    let result = rounds(options, &manifests, &scratch);
    // Empty unless a run failed half way.
    for row in &options.rows {
        let _ = std::fs::remove_file(scratch.join(format!("{}.raw", row.name())));
    }
    let _ = std::fs::remove_dir(&scratch);
    result
}

fn rounds(options: &Options, manifests: &[PathBuf], scratch: &Path) -> Result<bool, String> {
    let mut runs: Vec<Vec<Run>> = options.drivers.iter().map(|_| Vec::new()).collect();
    let mut differences: Vec<Differences> = options.drivers.iter().map(|_| Differences::new()).collect();
    for round in 0..options.rounds {
        for driver in order(options.drivers.len(), round) {
            let name = &options.drivers[driver].0;
            eprintln!("round {} of {}: {name}", round + 1, options.rounds);
            let mut run =
                quiet_run(options, &manifests[driver], scratch).map_err(|error| format!("{name}: {error}"))?;
            run.round = round + 1;
            runs[driver].push(run);
        }
        // The first driver has had its turn by the end of the first round.
        for driver in 0..options.drivers.len() {
            let Some(run) = runs[driver].last() else { continue };
            for row in &options.rows {
                let name = row.name();
                let (Some(picture), Some(reference)) = (run.pictures.get(&name), runs[0][0].pictures.get(&name)) else {
                    continue;
                };
                let differ = report::differing(picture, reference);
                if differ > 0 {
                    let worst = differences[driver].entry(name).or_default();
                    *worst = differ.max(*worst);
                }
            }
        }
        // Only a driver's first pictures are needed from here on.
        for runs in &mut runs {
            for run in runs.iter_mut().skip(1) {
                run.pictures.clear();
            }
        }
    }

    for ((driver, _), runs) in options.drivers.iter().zip(&runs) {
        let Some(first) = runs.first() else { continue };
        println!("== {driver}: {}", first.device);
        for row in &options.rows {
            let name = row.name();
            let found = runs.iter().filter_map(|run| run.rows.iter().find(|result| result.name == name));
            let (record, whole): (Vec<_>, Vec<_>) = found.map(|row| (row.record, row.whole)).unzip();
            let (record, whole) = (Times::middle(&record), Times::middle(&whole));
            let picture = first.pictures.get(&name).map_or_else(String::new, |picture| {
                format!("  picture {:016x} lit {}", report::hash(picture), report::lit(picture))
            });
            println!(
                "{name:<20} record {:8.4}  whole {:8.4}  (p10 {:.4}, p90 {:.4}) ms{picture}",
                record.median, whole.median, whole.p10, whole.p90
            );
        }
        let loads: Vec<f64> = runs.iter().filter_map(|run| run.load).collect();
        let loaded = runs.iter().filter(|run| run.loaded).count();
        let dropped: u32 = runs.iter().map(|run| run.dropped).sum();
        let kept = runs.len();
        println!("load {loads:.1?}, kept runs beside a busy GPU: {loaded} of {kept}, runs dropped for one: {dropped}");
    }

    if let Some(directory) = &options.pictures {
        for ((driver, _), runs) in options.drivers.iter().zip(&runs) {
            for (row, picture) in runs.first().map(|run| &run.pictures).into_iter().flatten() {
                let file = directory.join(format!("{row}-{driver}.ppm"));
                std::fs::write(&file, report::ppm(picture, WIDTH, HEIGHT))
                    .map_err(|error| format!("{}: {error}", file.display()))?;
            }
        }
    }
    if let Some(file) = &options.json {
        let drivers = options.drivers.iter().zip(&runs).zip(&differences);
        let drivers = drivers.map(|(((name, _), runs), differ)| driver_json(name, runs, differ, &options.rows));
        let json = Json::object([
            ("width", Json::Count(WIDTH.into())),
            ("height", Json::Count(HEIGHT.into())),
            ("rounds", Json::Count(options.rounds as u64)),
            ("max_gpu", Json::Count(options.max_gpu.into())),
            ("drivers", Json::List(drivers.collect())),
        ]);
        std::fs::write(file, format!("{json}\n")).map_err(|error| format!("{}: {error}", file.display()))?;
    }

    let mut equal = true;
    for ((driver, _), differences) in options.drivers.iter().zip(&differences) {
        for row in &options.rows {
            if let Some(pixels) = differences.get(&row.name()) {
                equal = false;
                let first = &options.drivers[0].0;
                eprintln!("{driver}: the picture of {} differs from {first}'s in {pixels} pixels", row.name());
            }
        }
    }
    Ok(equal)
}

fn main() {
    let options = match options(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("vkbench: {error}\n{USAGE}");
            std::process::exit(2);
        }
    };
    let result = match &options.child {
        Some(directory) => child(&options, directory).map(|()| true),
        None => parent(&options),
    };
    match result {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(error) => {
            eprintln!("vkbench: {error}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Options, String> {
        options(line.split(' ').map(String::from))
    }

    #[test]
    fn the_arguments() {
        let options = parse("--driver kk=a.json --driver ours=b.json --rows draws_2000,empty --loops 5 --rounds 3");
        let options = options.unwrap();
        assert_eq!(options.drivers.len(), 2);
        assert_eq!(options.rows, [Row::Draws(2000), Row::Empty]);
        assert_eq!((options.loops, options.rounds, options.max_gpu), (Some(5), 3, 30));
        for bad in ["", "--driver kk", "--driver a=b --driver a=c", "--driver a/b=c", "--rows x", "--loops 0", "--x 1"]
        {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_rows_have_the_names_of_the_json() {
        let names: Vec<_> = Row::ALL.iter().map(|row| row.name()).collect();
        let wanted = ["empty", "triangle", "draws_2000", "draws_10000", "draws_10000_plain", "passes_100"];
        assert_eq!(names, wanted);
        for row in Row::ALL.into_iter().chain(Row::EXTRA) {
            assert_eq!(Row::from_name(&row.name()), Some(row));
        }
    }

    #[test]
    fn every_driver_is_once_first() {
        let turns: Vec<Vec<usize>> = (0..3).map(|round| order(3, round).collect()).collect();
        assert_eq!(turns, [[0, 1, 2], [1, 2, 0], [2, 0, 1]]);
    }
}
