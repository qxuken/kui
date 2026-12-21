//! Moving a large, live view between L3 caches can cost a refresh. On
//! single-group systems with asymmetric L3s, prefer the larger cache just
//! for the heavy frame. Leave existing process and thread policies alone.
use std::{marker::PhantomData, mem, ptr, sync::OnceLock};
use windows_sys::Win32::System::{
    SystemInformation::{
        CpuSetInformation, GetLogicalProcessorInformation, GetSystemCpuSetInformation,
        RelationCache, SYSTEM_CPU_SET_INFORMATION, SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
    },
    Threading::{
        GetActiveProcessorGroupCount, GetCurrentProcess, GetCurrentThread, GetProcessAffinityMask,
        GetProcessDefaultCpuSets, GetThreadGroupAffinity, GetThreadSelectedCpuSets,
        SetThreadSelectedCpuSets,
    },
};

fn larger_cache(caches: impl Iterator<Item = (u32, usize)>) -> Option<usize> {
    let mut caches = caches.collect::<Vec<_>>();
    caches.sort_unstable();
    match caches.as_slice() {
        [.., (next, _), (size, mask)] if size > next && mask.count_ones() >= 4 => Some(*mask),
        _ => None,
    }
}

fn preferred() -> Option<Vec<u32>> {
    // SAFETY: these are plain Win32 records. Both queries receive the byte
    // capacity of aligned storage. Skip unsupported or larger topologies.
    unsafe {
        if GetActiveProcessorGroupCount() != 1 {
            return None;
        }
        let mut info: [SYSTEM_LOGICAL_PROCESSOR_INFORMATION; 256] = mem::zeroed();
        let mut bytes = mem::size_of_val(&info) as u32;
        if GetLogicalProcessorInformation(info.as_mut_ptr(), &mut bytes) == 0 {
            return None;
        }
        let records = &info[..bytes as usize / size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>()];
        let mask = larger_cache(records.iter().filter_map(|r| {
            if r.Relationship != RelationCache || r.Anonymous.Cache.Level != 3 {
                return None;
            }
            Some((r.Anonymous.Cache.Size, r.ProcessorMask))
        }))?;
        let mut sets: [SYSTEM_CPU_SET_INFORMATION; 64] = mem::zeroed();
        if GetSystemCpuSetInformation(
            sets.as_mut_ptr(),
            mem::size_of_val(&sets) as u32,
            &mut bytes,
            GetCurrentProcess(),
            0,
        ) == 0
        {
            return None;
        }
        let mut ids = Vec::new();
        for r in &sets[..bytes as usize / size_of::<SYSTEM_CPU_SET_INFORMATION>()] {
            if r.Size as usize != size_of::<SYSTEM_CPU_SET_INFORMATION>()
                || r.Type != CpuSetInformation
            {
                return None;
            }
            let cpu = r.Anonymous.CpuSet;
            // Skip machines with allocated CPU sets.
            if cpu.Group != 0 || cpu.Anonymous1.AllFlags & 2 != 0 {
                return None;
            }
            if mask & 1usize.checked_shl(cpu.LogicalProcessorIndex.into())? != 0 {
                ids.push(cpu.Id);
            }
        }
        ids.sort_unstable();
        (ids.len() == mask.count_ones() as usize).then_some(ids)
    }
}

pub(crate) struct Frame(&'static [u32], PhantomData<*mut ()>);

impl Frame {
    pub(super) fn enter() -> Option<Self> {
        static IDS: OnceLock<Option<Vec<u32>>> = OnceLock::new();
        let ids = IDS.get_or_init(preferred).as_deref()?;
        // SAFETY: pseudo-handles refer to the calling thread and process.
        // A one-element buffer suffices to detect any preexisting selection
        // (including insufficient capacity). Fail closed on any query error.
        unsafe {
            let process = GetCurrentProcess();
            let thread = GetCurrentThread();
            let (mut id, mut n) = (0, 0);
            let (mut affinity, mut system) = (0, 0);
            let mut group = mem::zeroed();
            if GetProcessAffinityMask(process, &mut affinity, &mut system) == 0
                || affinity != system
                || GetThreadGroupAffinity(thread, &mut group) == 0
                || group.Mask != system
                || GetProcessDefaultCpuSets(process, &mut id, 1, &mut n) == 0
                || n != 0
                || GetThreadSelectedCpuSets(thread, &mut id, 1, &mut n) == 0
                || n != 0
                || SetThreadSelectedCpuSets(thread, ids.as_ptr(), ids.len() as u32) == 0
            {
                return None;
            }
        }
        Some(Self(ids, PhantomData))
    }
}

fn still_selected(sorted_ids: &[u32], current: &mut [u32]) -> bool {
    current.sort_unstable();
    sorted_ids == current
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: Frame is !Send. Clear only our own selection, leaving
        // any changes made by the application during view construction.
        unsafe {
            let thread = GetCurrentThread();
            let mut current = [0; 64];
            let mut n = 0;
            if GetThreadSelectedCpuSets(thread, current.as_mut_ptr(), 64, &mut n) != 0
                && still_selected(self.0, &mut current[..n as usize])
            {
                SetThreadSelectedCpuSets(thread, ptr::null(), 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_a_unique_larger_cache() {
        assert_eq!(larger_cache([(32, 15)].into_iter()), None);
        assert_eq!(larger_cache([(32, 15), (32, 240)].into_iter()), None);
        assert_eq!(larger_cache([(96, 15), (32, 240)].into_iter()), Some(15));
    }

    #[test]
    fn selection_order_does_not_matter_but_application_changes_do() {
        assert!(still_selected(&[2, 4, 7], &mut [4, 7, 2]));
        assert!(!still_selected(&[2, 4, 7], &mut [4, 7, 3]));
        assert!(!still_selected(&[2, 4, 7], &mut [4, 7]));
    }

    #[test]
    fn selection_is_scoped_to_the_frame() {
        if let Some(frame) = Frame::enter() {
            assert!(Frame::enter().is_none());
            drop(frame);
            assert!(Frame::enter().is_some());
        }
    }
}
