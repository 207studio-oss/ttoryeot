use std::sync::mpsc;

const PIXELS_IN_FLIGHT: u32 = 200_000_000;

pub(crate) fn workers(jobs: usize, largest_page_pixels: u32) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let fitting = (PIXELS_IN_FLIGHT / largest_page_pixels.max(1)).max(1) as usize;
    cores.min(jobs).min(fitting)
}

pub(crate) fn run<S, T: Send, E>(
    jobs: usize,
    workers: usize,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) -> T + Sync,
    mut each: impl FnMut(usize, T) -> Result<(), E>,
) -> Result<(), E> {
    if workers < 2 {
        let mut state = state();
        return (0..jobs).try_for_each(|job| each(job, work(&mut state, job)));
    }
    std::thread::scope(|scope| {
        let (state, work) = (&state, &work);
        let finished: Vec<_> = (0..workers)
            .map(|first| {
                let (sender, receiver) = mpsc::sync_channel(1);
                scope.spawn(move || {
                    let mut state = state();
                    for job in (first..jobs).step_by(workers) {
                        if sender.send(work(&mut state, job)).is_err() {
                            break;
                        }
                    }
                });
                receiver
            })
            .collect();
        for job in 0..jobs {
            let Ok(done) = finished[job % workers].recv() else {
                break;
            };
            each(job, done)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::run;

    #[test]
    fn results_arrive_in_job_order_and_an_error_stops_delivery() {
        let mut seen = Vec::new();
        let result = run(
            20,
            3,
            || (),
            |(), job| job * 2,
            |job, value| {
                seen.push((job, value));
                if job == 11 { Err(job) } else { Ok(()) }
            },
        );
        assert_eq!(result, Err(11));
        assert_eq!(seen, (0..12).map(|job| (job, job * 2)).collect::<Vec<_>>());
    }
}
