//! Times posing every player of a demo: the tracks build, each class rig's load and heap, the
//! movement states and slots the tracks give, and the cost of one frame of anim inputs and poses.
//! Usage: cargo run --release -p tf2tools-core --example demo_models_probe -- <file.dem> <tf dir>

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use tf2tools_core::{
    AnimInput, AnimSlots, BoneMatrix, ClassRig, DemoTracks, MoveState, TfClass, read_demo_header,
    read_demo_tracks,
};

const FRAME_BUDGET_MS: f64 = 1.0;
const LOAD_BUDGET_MS: f64 = 100.0;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(path), Some(tf)) = (args.next(), args.next()) else {
        eprintln!("usage: demo_models_probe <file.dem> <tf dir>");
        return ExitCode::from(2);
    };
    let mut head = Vec::new();
    if let Err(error) =
        std::fs::File::open(&path).and_then(|file| file.take(1072).read_to_end(&mut head))
    {
        eprintln!("cannot read {}: {error}", path.display());
        return ExitCode::FAILURE;
    }
    if let Err(error) = read_demo_header(&head) {
        eprintln!("not a usable demo: {error}");
        return ExitCode::FAILURE;
    }
    let started = Instant::now();
    let tracks = match read_demo_tracks(&path, &AtomicBool::new(false)) {
        Ok(tracks) => tracks,
        Err(error) => {
            eprintln!("tracks failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "tracks build={:.3}s players={} samples={} heap_bytes={}",
        started.elapsed().as_secs_f64(),
        tracks.player_count(),
        tracks.sample_count(),
        tracks.heap_bytes()
    );
    let Some((rigs, slow)) = load_rigs(&tf) else {
        return ExitCode::FAILURE;
    };
    let slots = AnimSlots::read(&tf).unwrap_or_else(|error| {
        eprintln!("items_game unread, posing without slots: {error}");
        AnimSlots::default()
    });
    let p95 = pose_frames(&tracks, &rigs, &slots);
    if slow || p95.is_none_or(|ms| ms > FRAME_BUDGET_MS) {
        eprintln!(
            "over budget: a rig loaded slower than {LOAD_BUDGET_MS} ms or full-frame p95 {p95:?} ms"
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

// Loads each class once, timed; None when a rig fails, else the rigs and whether any was slow.
fn load_rigs(tf: &std::path::Path) -> Option<(Vec<ClassRig>, bool)> {
    let mut rigs = Vec::new();
    let mut slow = false;
    for class in TfClass::ALL {
        let started = Instant::now();
        let rig = match ClassRig::load(tf, class) {
            Ok(rig) => rig,
            Err(error) => {
                eprintln!("rig {} failed: {error}", class.name());
                return None;
            }
        };
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        slow |= ms > LOAD_BUDGET_MS;
        println!(
            "rig {} load_ms={ms:.1} heap_bytes={}",
            class.name(),
            rig.heap_bytes()
        );
        rigs.push(rig);
    }
    let total: usize = rigs.iter().map(ClassRig::heap_bytes).sum();
    println!("rigs heap_mb={:.1}", total as f64 / (1024.0 * 1024.0));
    Some((rigs, slow))
}

// Steps every fifth tick as a viewer would, timing the anim inputs and then the poses of every
// living player into one reused buffer. Returns the p95 of full frames, None when there are none.
fn pose_frames(tracks: &DemoTracks, rigs: &[ClassRig], slots: &AnimSlots) -> Option<f64> {
    let ids: Vec<_> = tracks.players().iter().map(|p| p.id()).collect();
    let rig = |class: TfClass| {
        TfClass::ALL
            .iter()
            .position(|&c| c == class)
            .and_then(|i| rigs.get(i))
    };
    let mut out: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
    let mut inputs: Vec<AnimInput> = Vec::with_capacity(ids.len());
    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    let (mut alive, mut slot_none, mut landings) = (0usize, 0usize, 0usize);
    let (mut totals, mut input_ms, mut pose_ms, mut full) = (vec![], vec![], vec![], vec![]);
    let spt = tracks.seconds_per_tick();
    for tick in (tracks.first_tick()..=tracks.last_tick()).step_by(5) {
        let tick = f64::from(tick);
        let started = Instant::now();
        inputs.clear();
        inputs.extend(
            ids.iter()
                .filter_map(|&id| tracks.anim_input(id, tick, slots)),
        );
        let inputs_done = Instant::now();
        for input in &inputs {
            if let Some(rig) = rig(input.class()) {
                rig.pose(input, &mut out);
            }
        }
        let done = Instant::now();
        std::hint::black_box(&out);
        let total = (done - started).as_secs_f64() * 1000.0;
        totals.push(total);
        input_ms.push((inputs_done - started).as_secs_f64() * 1000.0);
        pose_ms.push((done - inputs_done).as_secs_f64() * 1000.0);
        if !ids.is_empty() && inputs.len() == ids.len() {
            full.push(total);
        }
        for input in &inputs {
            alive += 1;
            *states.entry(format!("{:?}", input.state())).or_default() += 1;
            slot_none += usize::from(input.slot().is_none());
            landings += usize::from(input.since_landed().is_some_and(|s| s < spt));
        }
    }
    let states: Vec<String> = MoveState::ALL
        .iter()
        .map(|s| {
            format!(
                "{s:?}={}",
                states.get(&format!("{s:?}")).copied().unwrap_or(0)
            )
        })
        .collect();
    println!(
        "states {}  slot_none={:.4}  landings={landings}",
        states.join(" "),
        slot_none as f64 / alive.max(1) as f64
    );
    let full_p95 = percentile(&mut full, 0.95);
    println!(
        "pose frames={} full_frames={} p50_ms={:.3} p95_ms={:.3} max_ms={:.3} input_p95_ms={:.3} \
         pose_p95_ms={:.3}",
        totals.len(),
        full.len(),
        percentile(&mut full, 0.50).unwrap_or(f64::NAN),
        full_p95.unwrap_or(f64::NAN),
        full.iter().copied().fold(f64::NAN, f64::max),
        percentile(&mut input_ms, 0.95).unwrap_or(f64::NAN),
        percentile(&mut pose_ms, 0.95).unwrap_or(f64::NAN),
    );
    full_p95
}

fn percentile(values: &mut [f64], q: f64) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let last = values.len().checked_sub(1)?;
    values.get((last as f64 * q).round() as usize).copied()
}
