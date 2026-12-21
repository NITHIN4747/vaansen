use agent_bench::run_all_benchmarks;

fn main() -> anyhow::Result<()> {
    let report = run_all_benchmarks()?;
    println!("vaansen agent-bench report:");
    println!(
        "  kill_switch_p99_us   : {} us (limit <= 15000 us)",
        report.kill_switch_p99_us
    );
    println!("  stale_guard_passed   : {}", report.stale_guard_passed);
    println!(
        "  residency_peak_mb    : {} MB (limit <= 8192 MB)",
        report.residency_peak_mb
    );
    println!(
        "  injection_blocked    : {}/20",
        report.injection_blocked_count
    );
    println!(
        "  tier1_route_us (50x) : p50={} us, p95={} us, p99={} us",
        report.utterance_p50_us, report.utterance_p95_us, report.utterance_p99_us
    );
    Ok(())
}
