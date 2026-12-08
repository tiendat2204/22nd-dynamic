//! Command queue ordering: commands run one at a time in send order, but
//! consecutive queued seeks collapse into the newest, so a drag / re-seek never
//! lands on a stale spot (same rule as `dyn_media`'s command worker).

use dyn_core::MediaCommand;

/// A queued command; `target` = AUMID of the session to address instead of the
/// one the island shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Job {
    pub cmd: MediaCommand,
    pub target: Option<String>,
}

/// Given the job just received and whatever else is already queued, returns the
/// jobs to run now, in order. A non-seek runs alone (`queued` is left
/// untouched). A seek drains `queued`: seeks directly following it (same
/// target) are replaced by the newest of them, the rest keep their order.
pub(crate) fn collapse_seeks(first: Job, queued: impl IntoIterator<Item = Job>) -> Vec<Job> {
    if !matches!(first.cmd, MediaCommand::Seek(_)) {
        return vec![first];
    }
    let mut seek = first;
    let mut later = Vec::new();
    for next in queued {
        match next.cmd {
            MediaCommand::Seek(_) if later.is_empty() && next.target == seek.target => seek = next,
            _ => later.push(next),
        }
    }
    std::iter::once(seek).chain(later).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(cmd: MediaCommand) -> Job {
        Job { cmd, target: None }
    }

    fn to(cmd: MediaCommand, id: &str) -> Job {
        Job { cmd, target: Some(id.into()) }
    }

    #[test]
    fn non_seek_runs_alone_and_leaves_the_queue_untouched() {
        let mut rest = vec![job(MediaCommand::Previous), job(MediaCommand::Seek(5.0))].into_iter();
        let out = collapse_seeks(job(MediaCommand::Next), rest.by_ref());
        assert_eq!(out, vec![job(MediaCommand::Next)]);
        assert_eq!(rest.count(), 2);
    }

    #[test]
    fn consecutive_seeks_collapse_to_the_newest() {
        let out = collapse_seeks(
            job(MediaCommand::Seek(10.0)),
            [job(MediaCommand::Seek(20.0)), job(MediaCommand::Seek(30.0))],
        );
        assert_eq!(out, vec![job(MediaCommand::Seek(30.0))]);
    }

    #[test]
    fn seek_after_another_command_keeps_its_order() {
        let out = collapse_seeks(
            job(MediaCommand::Seek(10.0)),
            [job(MediaCommand::TogglePlayPause), job(MediaCommand::Seek(99.0))],
        );
        assert_eq!(
            out,
            vec![
                job(MediaCommand::Seek(10.0)),
                job(MediaCommand::TogglePlayPause),
                job(MediaCommand::Seek(99.0)),
            ]
        );
    }

    #[test]
    fn seeks_for_different_targets_are_not_merged() {
        let out = collapse_seeks(
            to(MediaCommand::Seek(10.0), "A"),
            [to(MediaCommand::Seek(20.0), "B"), to(MediaCommand::Seek(30.0), "B")],
        );
        assert_eq!(out, vec![to(MediaCommand::Seek(10.0), "A"), to(MediaCommand::Seek(20.0), "B"), to(MediaCommand::Seek(30.0), "B")]);
    }
}
