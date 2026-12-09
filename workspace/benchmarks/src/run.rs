use asb_options::Options;
use asb_profile::{Profiler, Reporter};
use asb_tasks::{Event, Events, TaskTrait};
use authdb::AuthDB;
use fs_extra::dir::CopyOptions;
use kvdb::IoStatsKind;
use std::fs;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

fn warmup(db: &mut dyn AuthDB, tasks: Box<dyn Iterator<Item = Events> + '_>, opts: &Options) {
    let time = Instant::now();

    for (epoch, events) in tasks.enumerate() {
        for event in events.0.into_iter() {
            if let Event::Write(key, value) = event {
                db.set(key, value);
            }
        }
        db.commit(epoch);
        if (epoch + 1) % opts.report_epoch == 0 {
            println!(
                "Time {:>7.3?}s, Warming up epoch: {:>5}",
                time.elapsed().as_secs_f64(),
                epoch + 1
            );
        }
    }

    db.flush_all();
    if let Some(backend) = db.backend() {
        backend.io_stats(IoStatsKind::SincePrevious);
    }
}

pub fn run_tasks(
    mut db: Box<dyn AuthDB>,
    // _backend_any: Arc<dyn Any>,
    tasks: Arc<dyn TaskTrait>,
    mut reporter: Reporter,
    opts: &Options,
) {
    println!("Start warming up");
    if opts.warmup_from.is_none() && !opts.no_warmup {
        warmup(&mut *db, tasks.warmup(), opts);
        if let Some(ref warmup_dir) = opts.warmup_to() {
            println!("Waiting for post ops");

            sleep(Duration::from_secs_f64(f64::max(
                1.0,
                opts.total_keys as f64 / 1e6,
            )));

            let _ = fs::remove_dir_all(warmup_dir);
            fs::create_dir_all(warmup_dir).unwrap();

            let mut copy_options = CopyOptions::new();
            copy_options.overwrite = true;
            copy_options.copy_inside = true;
            copy_options.content_only = true;
            println!("Writing warmup to {}", warmup_dir);
            let mut retry_cnt = 0usize;
            while retry_cnt < 10 {
                if let Err(e) = fs_extra::dir::copy(&opts.db_dir, warmup_dir, &copy_options) {
                    println!("Fail to save warmup file {:?}. Retry...", e);
                    retry_cnt += 1;
                } else {
                    println!("Writing done");
                    return;
                }
            }

            panic!("Retry limit exceeds!");
        }
    }
    println!("Warm up done");

    // Reset storage layer stats to exclude warmup data
    reporter.reset_storage_stats();

    let frequency = if opts.report_dir.is_none() { -1 } else { 250 };
    let mut profiler = Profiler::new(frequency);
    if opts.workload.is_some() {
        db.set_cost_tracking(true);
    }
    reporter.start();

    for (epoch, events) in tasks.tasks().enumerate() {
        if reporter.start_time.elapsed().as_secs() >= opts.max_time.unwrap_or(u64::MAX)
            || epoch + 1 >= opts.max_epoch.unwrap_or(usize::MAX)
        {
            profiler.tick();
            break;
        }

        if (epoch + 1) % opts.profile_epoch == 0 {
            profiler.tick();
        }

        if opts.workload.is_some() {
            db.reset_cost_counters();
        }

        let mut read_count = 0;
        let mut write_count = 0;

        for event in events.0.into_iter() {
            match event {
                Event::Read(key) => {
                    read_count += 1;
                    let ans = db.get(key);
                    if ans.is_none() {
                        reporter.notify_empty_read();
                    }
                }
                Event::Write(key, value) => {
                    write_count += 1;
                    db.set(key, value);
                }
            }
        }

        // Time commit separately
        let commit_start = Instant::now();
        db.commit(epoch);
        let commit_elapsed = commit_start.elapsed();

        if opts.workload.is_some() {
            if let Some((bytes, perms, dirty, l1, l2, l3)) = db.take_cost_counters() {
                let w = write_count.max(1) as f64;
                println!(
                    "[Unit {:>3}] writes={} commit_ms={:.3} bytes={} ({:.2} B/w) perms={} ({:.2}/w) dirty={} (L1={},L2={},L3={})",
                    epoch + 1,
                    write_count,
                    commit_elapsed.as_secs_f64() * 1000.0,
                    bytes,
                    bytes as f64 / w,
                    perms,
                    perms as f64 / w,
                    dirty,
                    l1,
                    l2,
                    l3
                );
            }
        }

        reporter.notify_epoch(epoch, read_count, write_count, commit_elapsed, &*db, opts);
    }

    reporter.collect_profiling(profiler);

    // Print optimization analysis statistics (if supported)
    db.print_optimization_stats();

    // Output tree height information
    if let Some(height) = db.get_tree_height() {
        println!("Tree height: {}", height);
    }
}
