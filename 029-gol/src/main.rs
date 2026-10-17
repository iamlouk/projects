#![allow(clippy::manual_range_contains)]
#![allow(clippy::needless_range_loop)]
#![feature(portable_simd)]

use clap::Parser;
use rayon::prelude::*;
use sdl2::event::Event;
use sdl2::keyboard::Keycode;
use sdl2::pixels::PixelFormatEnum;

mod colors;
mod continous;
mod continuous_vectorized;
mod flowlenia;
mod forestfire;
mod game_of_living;
mod gray_scott;
mod lenia;
mod ltl;
mod smoothlife;

pub trait CACell: Copy + Default + PartialEq + Send + Sync {
    fn init(&mut self, rng: &mut rand::prelude::ThreadRng, x: i64, y: i64);
    fn render(&self) -> sdl2::pixels::Color;
    fn update(
        &self,
        x: i64,
        y: i64,
        get_cell: impl Fn(i64, i64) -> Self,
        rng: &mut rand::prelude::ThreadRng,
    ) -> Self;

    /// L1 distance between two cell states, used by the headless liveness
    /// report. Numeric cells override this with |a - b|; the default counts
    /// differing cells as 1.
    fn activity_delta(&self, other: &Self) -> f64 {
        if self == other {
            0.0
        } else {
            1.0
        }
    }

    fn update_frame(
        old_state: &[[Self; CELLS_Y as usize]; CELLS_X as usize],
        new_state: &mut [[Self; CELLS_Y as usize]; CELLS_X as usize],
    ) {
        new_state
            .par_iter_mut()
            .enumerate()
            .for_each(|(x, new_col)| {
                Self::update_row(&old_state[x], new_col, old_state, x);
            });
    }

    fn update_row(
        old_row: &[Self; CELLS_Y as usize],
        new_row: &mut [Self; CELLS_Y as usize],
        old_grid: &[[Self; CELLS_Y as usize]; CELLS_X as usize],
        y: usize,
    ) {
        for (x, cell) in old_row.iter().enumerate() {
            let mut rng = rand::thread_rng();
            new_row[x] = cell.update(
                x as i64,
                y as i64,
                |i, j| {
                    let (i, j) = wrap_idxs(i, j);
                    old_grid[j][i]
                },
                &mut rng,
            );
        }
    }
}

fn create_grid<Cell: CACell + Default>() -> Box<[[Cell; CELLS_Y as usize]; CELLS_X as usize]> {
    unsafe {
        let mut boxed =
            Box::<[[std::mem::MaybeUninit<Cell>; CELLS_Y as usize]; CELLS_X as usize]>::new_uninit(
            );
        let ptr = boxed.as_mut_ptr();
        for i in 0..(CELLS_X as usize) {
            for j in 0..(CELLS_Y as usize) {
                (*ptr)[i][j] = std::mem::MaybeUninit::new(Cell::default());
            }
        }
        std::mem::transmute(boxed)
    }
}

const CELLS_X: u32 = 750;
const CELLS_Y: u32 = 750;

#[derive(Debug, Clone, Copy, Default, clap::ValueEnum)]
pub enum CAType {
    GameOfLiving,
    ForestFire,
    Colors,
    Continuous,
    #[default]
    ContinuousVectorized,
    SmoothLife,
    Lenia,
    FlowLenia,
    LargerThanLife,
    GrayScott,
}

#[derive(Debug, Parser)]
#[command(name = "gol")]
#[command(about = "Cellular Automaton simulation")]
struct Args {
    /// Headless mode (no window, just compute and report FPS)
    #[arg(long)]
    headless: bool,

    /// Number of frames to run in headless mode
    #[arg(long, default_value_t = 1000)]
    frames: u64,

    /// Print a liveness report every N steps in headless mode (0 = only at the end)
    #[arg(long, default_value_t = 100)]
    probe: u64,

    /// Number of threads for Rayon
    #[arg(long, default_value_t = 4)]
    threads: usize,

    /// CA type to run
    #[arg(long, value_enum, default_value_t = CAType::ContinuousVectorized)]
    ca: CAType,
}

fn wrap_idxs(mut i: i64, mut j: i64) -> (usize, usize) {
    if i < 0 {
        i += CELLS_X as i64;
    } else if i >= CELLS_X as i64 {
        i -= CELLS_X as i64;
    }
    if j < 0 {
        j += CELLS_Y as i64;
    } else if j >= CELLS_Y as i64 {
        j -= CELLS_Y as i64;
    }
    (i as usize, j as usize)
}

pub fn run<Cell: CACell>(ca_name: &str) {
    let sdl_context = sdl2::init().unwrap();
    let video_subsystem = sdl_context.video().unwrap();

    let window = video_subsystem
        .window(&format!("Rust CA ({})", ca_name), CELLS_X, CELLS_Y)
        .position_centered()
        .build()
        .unwrap();

    let mut canvas = window.into_canvas().build().unwrap();

    let texture_creator = canvas.texture_creator();
    let mut texture = texture_creator
        .create_texture_streaming(PixelFormatEnum::ARGB8888, CELLS_X, CELLS_Y)
        .unwrap();

    let mut cells_prev = Some(create_grid::<Cell>());
    let mut cells_next = Some(create_grid::<Cell>());

    {
        let mut rng = rand::thread_rng();
        let cells = cells_next.as_mut().unwrap();
        for i in 0..(CELLS_X as i64) {
            for j in 0..(CELLS_Y as i64) {
                cells[i as usize][j as usize].init(&mut rng, i, j);
            }
        }
    }

    let t0 = std::time::Instant::now();
    let mut frames: u64 = 0;
    let mut last_fps_update = std::time::Instant::now();
    let mut events = sdl_context.event_pump().unwrap();
    let target_frame_duration = std::time::Duration::from_nanos(1_000_000_000 / 60);
    'mainloop: loop {
        let frame_start = std::time::Instant::now();

        for e in events.poll_iter() {
            match e {
                Event::Quit { .. }
                | Event::KeyDown {
                    keycode: Some(Keycode::Escape),
                    ..
                } => {
                    break 'mainloop;
                }
                _ => {}
            }
        }

        texture
            .with_lock(None, |buffer, pitch| {
                let cells = cells_next.as_ref().unwrap();
                for y in 0..(CELLS_Y as usize) {
                    let row = y * pitch;
                    for x in 0..(CELLS_X as usize) {
                        let c = cells[x][y].render();
                        let i = row + x * 4;
                        // ARGB8888 little-endian byte order: B, G, R, A
                        buffer[i] = c.b;
                        buffer[i + 1] = c.g;
                        buffer[i + 2] = c.r;
                        buffer[i + 3] = 0xFF;
                    }
                }
            })
            .unwrap();
        canvas.clear();
        canvas.copy(&texture, None, None).unwrap();
        canvas.present();

        // update (whole-frame hook, uses the optimized path where available)
        let old_state: Box<_> = cells_next.take().unwrap();
        let mut new_state: Box<_> = cells_prev.take().unwrap();

        Cell::update_frame(&old_state, &mut new_state);
        cells_prev = Some(old_state);
        cells_next = Some(new_state);

        frames += 1;

        // Update FPS display once per second
        if frame_start.duration_since(last_fps_update) >= std::time::Duration::from_secs(1) {
            let elapsed_seconds = frame_start.duration_since(t0).as_secs_f32();
            let fps = frames as f32 / elapsed_seconds;
            canvas
                .window_mut()
                .set_title(&format!(
                    "Rust CA ({}) - {:.1} FPS, {} steps",
                    ca_name, fps, frames
                ))
                .unwrap();
            last_fps_update = frame_start;
        }

        // Limit to 60 FPS
        let elapsed = frame_start.elapsed();
        if elapsed < target_frame_duration {
            std::thread::sleep(target_frame_duration - elapsed);
        }
    }

    let duration = std::time::Instant::now() - t0;
    eprintln!("avg. FPS: {}", (frames as f64) / duration.as_secs_f64());
}

/// Headless liveness report: compare the current grid against the snapshot
/// from the last report (net change) and against an empty grid (mass).
///   mass    = mean L1 distance per cell from the default/empty cell
///             (numeric CAs: mean state value; enum CAs: fraction of
///             non-default cells)
///   activity = mean |delta| per cell per step since the last report
///   changed  = fraction of cells with net change > 1e-4
///   verdict  = dead (mass ~= 0) / static (mass but no motion) / active
fn report_activity<Cell: CACell>(
    step: u64,
    since: u64,
    current: &[[Cell; CELLS_Y as usize]; CELLS_X as usize],
    snapshot: &mut [[Cell; CELLS_Y as usize]; CELLS_X as usize],
) {
    let cells = (CELLS_X as usize * CELLS_Y as usize) as f64;

    let (sum, changed) = current
        .par_iter()
        .zip(snapshot.par_iter())
        .map(|(cc, sc)| {
            cc.iter()
                .zip(sc.iter())
                .fold((0f64, 0u64), |(s, ch), (c, o)| {
                    let d = c.activity_delta(o);
                    (s + d, ch + (d > 1e-4) as u64)
                })
        })
        .reduce(|| (0f64, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));

    let empty = Cell::default();
    let mass: f64 = current
        .par_iter()
        .map(|cc| cc.iter().map(|c| c.activity_delta(&empty)).sum::<f64>())
        .sum();

    // refresh the snapshot for the next report
    for (dcol, scol) in snapshot.iter_mut().zip(current.iter()) {
        for (d, s) in dcol.iter_mut().zip(scol.iter()) {
            *d = *s;
        }
    }

    let interval = (step - since).max(1) as f64;
    let activity = sum / cells / interval;
    let mass = mass / cells;
    let changed = changed as f64 / cells;
    let verdict = if mass < 1e-9 {
        "dead"
    } else if activity < 1e-7 {
        "static"
    } else {
        "active"
    };
    let changed_pct = changed * 100.0;
    println!(
        "step {step}: mass={mass:.3e}/cell activity={activity:.3e}/cell/step changed={changed_pct:.2}% -> {verdict}"
    );
}

/// Headless simulation - just compute, no rendering. Every `probe_every`
/// steps (and once at the end) a liveness report is printed; 0 disables the
/// periodic reports.
fn run_headless<Cell: CACell>(num_frames: u64, probe_every: u64) -> f64 {
    let mut cells_prev: Box<[[Cell; CELLS_Y as usize]; CELLS_X as usize]> = create_grid();
    let mut cells_next: Box<[[Cell; CELLS_Y as usize]; CELLS_X as usize]> = create_grid();

    // Initialize
    {
        let mut rng = rand::thread_rng();
        for i in 0..(CELLS_X as i64) {
            for j in 0..(CELLS_Y as i64) {
                cells_next[i as usize][j as usize].init(&mut rng, i, j);
            }
        }
    }

    // state at the last liveness report
    let mut snapshot: Box<[[Cell; CELLS_Y as usize]; CELLS_X as usize]> = create_grid();
    for (dcol, scol) in snapshot.iter_mut().zip(cells_next.iter()) {
        for (d, s) in dcol.iter_mut().zip(scol.iter()) {
            *d = *s;
        }
    }
    let mut last_probe: u64 = 0;

    let t0 = std::time::Instant::now();
    let mut frames: u64 = 0;

    while frames < num_frames {
        let old_state = cells_next;
        let mut new_state = cells_prev;

        Cell::update_frame(&old_state, &mut new_state);

        cells_prev = old_state;
        cells_next = new_state;
        frames += 1;

        if probe_every > 0 && frames.is_multiple_of(probe_every) {
            report_activity(frames, last_probe, &cells_next, &mut snapshot);
            last_probe = frames;
        }
    }

    if frames != last_probe {
        report_activity(frames, last_probe, &cells_next, &mut snapshot);
    }

    let duration = t0.elapsed();
    (frames as f64) / duration.as_secs_f64()
}

fn main() {
    let args = Args::parse();

    rayon::ThreadPoolBuilder::new()
        .num_threads(args.threads)
        .build_global()
        .unwrap();

    match args.ca {
        CAType::GameOfLiving => {
            if args.headless {
                let fps = run_headless::<game_of_living::Cell>(args.frames, args.probe);
                println!("Game of Living - avg. FPS: {:.1}", fps);
            } else {
                run::<game_of_living::Cell>("game-of-living");
            }
        }
        CAType::ForestFire => {
            if args.headless {
                let fps = run_headless::<forestfire::Cell>(args.frames, args.probe);
                println!("Forest Fire - avg. FPS: {:.1}", fps);
            } else {
                run::<forestfire::Cell>("forest-fire");
            }
        }
        CAType::Colors => {
            if args.headless {
                let fps = run_headless::<colors::Cell>(args.frames, args.probe);
                println!("Colors - avg. FPS: {:.1}", fps);
            } else {
                run::<colors::Cell>("colors");
            }
        }
        CAType::Continuous => {
            if args.headless {
                let fps = run_headless::<continous::Cell>(args.frames, args.probe);
                println!("Continuous - avg. FPS: {:.1}", fps);
            } else {
                run::<continous::Cell>("continuous");
            }
        }
        CAType::ContinuousVectorized => {
            if args.headless {
                let fps = run_headless::<continuous_vectorized::Cell>(args.frames, args.probe);
                println!("Continuous (SIMD) - avg. FPS: {:.1}", fps);
            } else {
                run::<continuous_vectorized::Cell>("continuous-vectorized");
            }
        }
        CAType::SmoothLife => {
            if args.headless {
                let fps = run_headless::<smoothlife::Cell>(args.frames, args.probe);
                println!("SmoothLife - avg. FPS: {:.1}", fps);
            } else {
                run::<smoothlife::Cell>("smooth-life");
            }
        }
        CAType::Lenia => {
            if args.headless {
                let fps = run_headless::<lenia::Cell>(args.frames, args.probe);
                println!("Lenia - avg. FPS: {:.1}", fps);
            } else {
                run::<lenia::Cell>("lenia");
            }
        }
        CAType::FlowLenia => {
            if args.headless {
                let fps = run_headless::<flowlenia::Cell>(args.frames, args.probe);
                println!("FlowLenia - avg. FPS: {:.1}", fps);
            } else {
                run::<flowlenia::Cell>("flow-lenia");
            }
        }
        CAType::LargerThanLife => {
            if args.headless {
                let fps = run_headless::<ltl::Cell>(args.frames, args.probe);
                println!("Larger than Life - avg. FPS: {:.1}", fps);
            } else {
                run::<ltl::Cell>("larger-than-life");
            }
        }
        CAType::GrayScott => {
            if args.headless {
                let fps = run_headless::<gray_scott::Cell>(args.frames, args.probe);
                println!("Gray-Scott - avg. FPS: {:.1}", fps);
            } else {
                run::<gray_scott::Cell>("gray-scott");
            }
        }
    }
}
