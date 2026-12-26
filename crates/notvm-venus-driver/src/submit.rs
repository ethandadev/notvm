//! Submits, fences and semaphores. Nothing here waits for the GPU or for another submit: a wait of
//! the guest is asked with a timeout of 0, and a submit that could only be made after one is
//! refused.

use std::sync::Arc;

use notvm_mtl::Gpu;
use notvm_venus::generated::{
    Command, Reply, VkSemaphoreCreateInfo, VkSemaphoreCreateInfoNext, VkSubmitInfo, VkSubmitInfo2, VkSubmitInfoNext,
};
use notvm_vk::sync::{Fence, Semaphore};
use notvm_vk::{CommandBuffer, Submit};

use crate::handles::{id, tag};
use crate::{code, CoreDriver, State, VkResult, NOT_READY, REFUSED, SUCCESS, TIMEOUT, UNKNOWN};

/// One batch with its handles not yet looked up.
struct Batch {
    waits: Vec<(u64, u64)>,
    commands: Vec<u64>,
    signals: Vec<(u64, u64)>,
}

fn batch(info: &VkSubmitInfo) -> VkResult<Batch> {
    let mut values = None;
    for next in &info.next {
        // Device groups and protected submits are not offered.
        let VkSubmitInfoNext::TimelineSemaphoreSubmitInfo(timeline) = next else { return Err(REFUSED) };
        values = Some(timeline);
    }
    // The values of binary semaphores mean nothing, and need not be given.
    let name = |semaphores: &[u64], values: Option<&Vec<u64>>| -> VkResult<Vec<(u64, u64)>> {
        match values {
            Some(values) if !values.is_empty() && values.len() != semaphores.len() => Err(UNKNOWN),
            _ => Ok(semaphores
                .iter()
                .enumerate()
                .map(|(i, &semaphore)| (semaphore, values.and_then(|v| v.get(i)).copied().unwrap_or(0)))
                .collect()),
        }
    };
    Ok(Batch {
        waits: name(&info.wait_semaphores, values.map(|v| &v.wait_semaphore_values))?,
        commands: info.command_buffers.clone(),
        signals: name(&info.signal_semaphores, values.map(|v| &v.signal_semaphore_values))?,
    })
}

fn batch2(info: &VkSubmitInfo2) -> VkResult<Batch> {
    if info.flags != 0 {
        return Err(REFUSED);
    }
    Ok(Batch {
        waits: info.wait_semaphore_infos.iter().map(|one| (one.semaphore, one.value)).collect(),
        commands: info.command_buffer_infos.iter().map(|one| one.command_buffer).collect(),
        signals: info.signal_semaphore_infos.iter().map(|one| (one.semaphore, one.value)).collect(),
    })
}

fn semaphores<G: Gpu>(state: &State<G>, names: &[(u64, u64)]) -> VkResult<Vec<(Arc<Semaphore>, u64)>> {
    let find = |&(handle, value): &(u64, u64)| Ok((state.semaphores.get(id(handle)).map_err(code)?.clone(), value));
    names.iter().map(find).collect()
}

fn borrowed(list: &[(Arc<Semaphore>, u64)]) -> Vec<(&Semaphore, u64)> {
    list.iter().map(|(semaphore, value)| (semaphore.as_ref(), *value)).collect()
}

fn submit_one<G: Gpu>(state: &mut State<G>, batch: &Batch, fence: Option<&Fence>) -> VkResult {
    let waits = semaphores(state, &batch.waits)?;
    let signals = semaphores(state, &batch.signals)?;
    for (i, (semaphore, value)) in waits.iter().enumerate() {
        let taken_twice = !semaphore.is_timeline() && waits[..i].iter().any(|(other, _)| Arc::ptr_eq(other, semaphore));
        // A wait that only a later submit or the host could end would hold the context.
        if taken_twice || !state.core.submits_at_once(semaphore, *value).map_err(code)? {
            return Err(REFUSED);
        }
    }
    // The core takes all buffers of a batch at once, so they are taken out of their table for it.
    let mut taken: Vec<(u64, CommandBuffer<G>)> = Vec::with_capacity(batch.commands.len());
    let mut result = Ok(());
    for (i, &handle) in batch.commands.iter().enumerate() {
        match state.command_buffers.get_mut(id(handle)) {
            // Twice would be two names for one thing.
            Ok(recording) if !batch.commands[..i].contains(&handle) => {
                taken.push((handle, std::mem::take(&mut recording.core)));
            }
            _ => {
                result = Err(UNKNOWN);
                break;
            }
        }
    }
    if result.is_ok() {
        let (waits, signals) = (borrowed(&waits), borrowed(&signals));
        let commands = taken.iter_mut().map(|(_, buffer)| buffer).collect();
        let submit = Submit { waits: &waits, commands, signals: &signals };
        result = state.core.submit(vec![submit], fence).map_err(code);
    }
    for (handle, buffer) in taken {
        if let Ok(recording) = state.command_buffers.get_mut(id(handle)) {
            recording.core = buffer;
        }
    }
    result
}

fn submit<G: Gpu>(state: &mut State<G>, batches: Vec<VkResult<Batch>>, fence: u64) -> VkResult {
    let fence = match fence {
        0 => None,
        handle => Some(state.fences.get(id(handle)).map_err(code)?.clone()),
    };
    let batches = batches.into_iter().collect::<VkResult<Vec<_>>>()?;
    if batches.is_empty() {
        return state.core.submit(Vec::new(), fence.as_deref()).map_err(code);
    }
    let last = batches.len() - 1;
    for (i, batch) in batches.iter().enumerate() {
        submit_one(state, batch, fence.as_deref().filter(|_| i == last))?;
    }
    Ok(())
}

pub(crate) fn create_semaphore<G: Gpu>(state: &mut State<G>, info: &VkSemaphoreCreateInfo) -> VkResult<u64> {
    let mut semaphore = None;
    for next in &info.next {
        match next {
            VkSemaphoreCreateInfoNext::SemaphoreTypeCreateInfo(kind) => {
                semaphore = (kind.semaphore_type == 1).then(|| Semaphore::timeline(kind.initial_value));
            }
            VkSemaphoreCreateInfoNext::ExportSemaphoreCreateInfo(export) if export.handle_types == 0 => {}
            VkSemaphoreCreateInfoNext::ExportSemaphoreCreateInfo(_) => return Err(REFUSED),
        }
    }
    let semaphore = Arc::new(semaphore.unwrap_or_else(Semaphore::binary));
    let id = state.semaphores.insert(semaphore).map_err(code)?;
    Ok(tag(state.slot, id))
}

/// `None` for a command that is not one of these.
pub(crate) fn answer<G: Gpu>(
    driver: &mut CoreDriver<G>,
    command: &Command,
    reply: &mut Reply,
) -> VkResult<Option<i32>> {
    let result = match command {
        Command::QueueSubmit(c) => {
            let batches = c.submits.iter().map(batch).collect();
            submit(driver.state(c.queue)?, batches, c.fence).map(|()| SUCCESS)?
        }
        Command::QueueSubmit2(c) => {
            let batches = c.submits.iter().map(batch2).collect();
            submit(driver.state(c.queue)?, batches, c.fence).map(|()| SUCCESS)?
        }
        Command::ResetFences(c) => {
            let state = driver.state(c.device)?;
            for &fence in &c.fences {
                state.fences.get(id(fence)).map_err(code)?.reset();
            }
            SUCCESS
        }
        Command::GetFenceStatus(c) => {
            let state = driver.state(c.device)?;
            let fence = state.fences.get(id(c.fence)).map_err(code)?;
            if fence.is_signaled(state.core.queue()).map_err(code)? {
                SUCCESS
            } else {
                NOT_READY
            }
        }
        Command::WaitForFences(c) => {
            let state = driver.state(c.device)?;
            let find = |&fence: &u64| state.fences.get(id(fence)).map(Arc::as_ref).map_err(code);
            let fences = c.fences.iter().map(find).collect::<VkResult<Vec<_>>>()?;
            // Whatever the guest asks, nothing is waited for.
            if state.core.wait_fences(&fences, c.wait_all != 0, 0).map_err(code)? {
                SUCCESS
            } else {
                TIMEOUT
            }
        }
        Command::GetSemaphoreCounterValue(c) => {
            let state = driver.state(c.device)?;
            let semaphore = state.semaphores.get(id(c.semaphore)).map_err(code)?;
            if !semaphore.is_timeline() {
                return Err(UNKNOWN);
            }
            let value = state.core.semaphore_value(semaphore).map_err(code)?;
            if let Reply::GetSemaphoreCounterValue(reply) = reply {
                reply.value = value;
            }
            SUCCESS
        }
        Command::WaitSemaphores(c) => {
            let state = driver.state(c.device)?;
            let info = &c.wait_info;
            if info.semaphores.len() != info.values.len() {
                return Err(UNKNOWN);
            }
            let names: Vec<_> = info.semaphores.iter().copied().zip(info.values.iter().copied()).collect();
            let found = semaphores(state, &names)?;
            // Bit 1: any of them.
            if state.core.wait_semaphores(&borrowed(&found), info.flags & 1 != 0, 0).map_err(code)? {
                SUCCESS
            } else {
                TIMEOUT
            }
        }
        Command::SignalSemaphore(c) => {
            let state = driver.state(c.device)?;
            let semaphore = state.semaphores.get(id(c.signal_info.semaphore)).map_err(code)?;
            if !semaphore.is_timeline() {
                return Err(UNKNOWN);
            }
            semaphore.signal(c.signal_info.value).map_err(code)?;
            SUCCESS
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}
