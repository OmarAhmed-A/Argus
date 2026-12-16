/// No pressure is reported, so caches are never trimmed on its account.
pub(crate) fn available_memory() -> usize {
    usize::MAX
}

pub(crate) fn decommit_unused_heaps() {}

pub(crate) fn release_process_memory() {}

pub(crate) fn reduced(_headroom: usize, _was_reduced: bool) -> bool {
    false
}
