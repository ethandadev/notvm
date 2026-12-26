//! Objects, replies, rings and what a hostile guest might try, with streams from our encoder.

use std::sync::Arc;

use notvm_venus::codec::{Item, Writer};
use notvm_venus::command::{number, Range, RingInfo};
use notvm_venus::driver::{BufferInfo, Call, Cmd, Recorder};
use notvm_venus::encode::Stream;
use notvm_venus::generated::{
    Command, VkPipelineRasterizationLineStateCreateInfo, VkPipelineRasterizationStateCreateInfo,
    VkPipelineRasterizationStateCreateInfoNext, WaitRingSeqnoMESA,
};
use notvm_venus::handles::Kind;
use notvm_venus::memory::{Plain, Resources, SharedMemory};
use notvm_venus::wire::Reader;
use notvm_venus::{ring, Context, Error};

/// Resource 1 is the only one there is.
struct One(Arc<Plain>);

impl Resources for One {
    fn get(&self, resource: u32) -> Option<Arc<dyn SharedMemory>> {
        (resource == 1).then(|| self.0.clone() as Arc<dyn SharedMemory>)
    }
}

const DEVICE: u64 = 1;
const INFO: BufferInfo = BufferInfo { flags: 0, size: 4096, usage: 0x80, sharing_mode: 0 };

fn context() -> (Context<Recorder, One>, Arc<Plain>) {
    let memory = Arc::new(Plain::new(4096));
    let mut context = Context::new(Recorder::default(), One(memory.clone()));
    context.adopt(DEVICE, Kind::Device, 7, 0).unwrap();
    (context, memory)
}

fn range(offset: u64, size: u64) -> Range {
    Range { resource: 1, offset, size }
}

fn submit(context: &mut Context<Recorder, One>, build: impl FnOnce(&mut Stream)) -> Option<Error> {
    let mut stream = Stream::new();
    build(&mut stream);
    context.submit(&stream.bytes).err()
}

fn word(memory: &Plain, offset: u64) -> u32 {
    let mut bytes = [0; 4];
    memory.read(offset, &mut bytes).unwrap();
    u32::from_le_bytes(bytes)
}

#[test]
fn objects_live_and_die_and_replies_arrive() {
    let (mut context, memory) = context();
    let error = submit(&mut context, |s| {
        s.set_reply_stream(range(1024, 512))
            .create_buffer(DEVICE, INFO, 10, true)
            .create_command_pool(DEVICE, 11)
            .allocate_command_buffers(DEVICE, 11, &[12, 13], true)
            .begin(12, true)
            .draw(12, 3)
            .end(12, true)
            .free_command_buffers(DEVICE, 11, &[13, 0])
            .destroy_buffer(DEVICE, 10)
            .destroy_buffer(DEVICE, 0)
            .destroy_command_pool(DEVICE, 11);
    });
    assert_eq!(error, None);
    // Only the device is left: the pool took command buffer 12 with it.
    assert_eq!(context.objects().len(), 1);
    // CreateBuffer: number, success, pointer, the guest's id.
    assert_eq!(word(&memory, 1024), number::CREATE_BUFFER);
    assert_eq!(word(&memory, 1028), 0);
    assert_eq!(word(&memory, 1032), 1);
    assert_eq!(word(&memory, 1040), 10);
    // Then AllocateCommandBuffers: number, success, count, ids.
    assert_eq!(word(&memory, 1048), number::ALLOCATE_COMMAND_BUFFERS);
    assert_eq!(word(&memory, 1056), 2);
    assert_eq!(word(&memory, 1064), 12);
    assert_eq!(word(&memory, 1072), 13);
    assert_eq!(word(&memory, 1080), number::BEGIN_COMMAND_BUFFER);
}

#[test]
fn a_driver_that_fails_leaves_no_object() {
    let memory = Arc::new(Plain::new(64));
    let mut driver = Recorder::default();
    driver.fail_next = Some(-2);
    let mut context = Context::new(driver, One(memory.clone()));
    context.adopt(DEVICE, Kind::Device, 7, 0).unwrap();
    let error = submit(&mut context, |s| {
        s.set_reply_stream(range(0, 64)).create_buffer(DEVICE, INFO, 10, true);
    });
    assert_eq!(error, None);
    assert_eq!(context.objects().len(), 1);
    assert_eq!(word(&memory, 4) as i32, -2);
}

#[test]
fn bad_handles_end_the_context() {
    type Build = fn(&mut Stream);
    let cases: [(u64, Build); 6] = [
        (99, |s| {
            s.destroy_buffer(DEVICE, 99);
        }),
        (0, |s| {
            s.create_buffer(DEVICE, INFO, 0, false);
        }),
        (DEVICE, |s| {
            s.create_buffer(DEVICE, INFO, DEVICE, false);
        }),
        // A device is not a buffer.
        (DEVICE, |s| {
            s.destroy_buffer(DEVICE, DEVICE);
        }),
        (5, |s| {
            s.create_command_pool(DEVICE, 4).allocate_command_buffers(DEVICE, 4, &[5, 5], false);
        }),
        // Gone with its pool.
        (5, |s| {
            s.create_command_pool(DEVICE, 4)
                .allocate_command_buffers(DEVICE, 4, &[5], false)
                .destroy_command_pool(DEVICE, 4)
                .begin(5, false);
        }),
    ];
    for (id, build) in cases {
        let (mut context, _) = context();
        assert_eq!(submit(&mut context, build), Some(Error::Handle(id)));
        assert!(context.is_dead());
        assert_eq!(context.submit(&[]), Err(Error::Dead));
    }
}

#[test]
fn drawing_needs_a_recording_command_buffer() {
    let (mut context, _) = context();
    let error = submit(&mut context, |s| {
        s.create_command_pool(DEVICE, 4).allocate_command_buffers(DEVICE, 4, &[5], false).draw(5, 3);
    });
    assert!(matches!(error, Some(Error::Invalid(_))));
    let draws = |call: &&Call| matches!(call, Call::Record(..));
    assert_eq!(context.driver().calls.iter().filter(draws).count(), 0);
}

#[test]
fn replies_stay_inside_their_range() {
    let (mut context, memory) = context();
    let error = submit(&mut context, |s| {
        s.set_reply_stream(range(0, 8)).create_buffer(DEVICE, INFO, 10, true);
    });
    assert_eq!(error, Some(Error::Memory));
    assert_eq!(word(&memory, 0), 0);
    for bad in [range(4000, 200), range(u64::MAX, 2)] {
        let (mut context, _) = self::context();
        let error = submit(&mut context, |s| {
            s.set_reply_stream(bad);
        });
        assert_eq!(error, Some(Error::Memory));
    }
}

#[test]
fn streams_in_shared_memory_run_but_do_not_nest() {
    let (mut context, memory) = context();
    let mut inner = Stream::new();
    inner.create_buffer(DEVICE, INFO, 10, false);
    memory.write(256, &inner.bytes).unwrap();
    let inner_range = range(256, inner.bytes.len() as u64);
    let error = submit(&mut context, |s| {
        s.execute_streams(&[inner_range]);
    });
    assert_eq!(error, None);
    assert_eq!(context.objects().len(), 2);

    let mut again = Stream::new();
    again.execute_streams(&[inner_range]);
    memory.write(1024, &again.bytes).unwrap();
    let error = submit(&mut context, |s| {
        s.execute_streams(&[range(1024, again.bytes.len() as u64)]);
    });
    assert!(matches!(error, Some(Error::Invalid(_))));
}

/// Head, tail, status, one word of extra, then 256 bytes of buffer at 64.
fn layout() -> RingInfo {
    RingInfo {
        range: range(0, 320),
        idle_timeout: 0,
        head: 0,
        tail: 4,
        status: 8,
        buffer: 64,
        buffer_size: 256,
        extra: 12,
        extra_size: 4,
    }
}

/// Writes at the guest's end of the ring and moves the tail.
fn push(memory: &Plain, tail: &mut u32, bytes: &[u8]) {
    for &byte in bytes {
        memory.write(64 + u64::from(*tail % 256), &[byte]).unwrap();
        *tail = tail.wrapping_add(1);
    }
    memory.store(4, *tail).unwrap();
}

#[test]
fn a_ring_runs_commands_across_its_end() {
    for monitor in [false, true] {
        let (mut context, memory) = context();
        // The counters may start anywhere; this also crosses their own wrap.
        let mut tail = u32::MAX - 100;
        memory.store(0, tail).unwrap();
        memory.store(4, tail).unwrap();
        let error = submit(&mut context, |s| {
            s.create_ring(3, &layout(), monitor);
        });
        assert_eq!(error, None);
        assert_eq!(context.poll_ring(3), Ok(0));
        for id in 10..20 {
            let mut command = Stream::new();
            command.create_buffer(DEVICE, INFO, id, false).write_ring_extra(3, 0, id as u32);
            push(&memory, &mut tail, &command.bytes);
            assert_eq!(context.poll_ring(3), Ok(command.bytes.len()));
            assert_eq!(memory.load(0), Ok(tail));
            assert_eq!(memory.load(12), Ok(id as u32));
        }
        assert_eq!(context.objects().len(), 11);
        context.set_idle(3).unwrap();
        assert_eq!(memory.load(8), Ok(ring::ALIVE | ring::IDLE));
        // Work ends the idleness.
        let mut command = Stream::new();
        command.write_ring_extra(3, 0, 1);
        push(&memory, &mut tail, &command.bytes);
        assert_eq!(context.poll_ring(3), Ok(command.bytes.len()));
        assert_eq!(memory.load(8), Ok(ring::ALIVE));
        let error = submit(&mut context, |s| {
            s.destroy_ring(3);
        });
        assert_eq!(error, None);
        assert_eq!(context.poll_ring(3), Err(Error::Handle(3)));
    }
}

#[test]
fn a_bad_ring_is_refused() {
    let good = layout();
    let bad = [
        RingInfo { buffer_size: 100, ..good },
        RingInfo { buffer_size: 1 << 40, ..good },
        RingInfo { head: 64, ..good },
        RingInfo { tail: 0, ..good },
        RingInfo { status: 9, ..good },
        RingInfo { extra: u64::MAX, ..good },
        RingInfo { range: range(0, 8192), ..good },
    ];
    for info in bad {
        let (mut context, _) = context();
        let error = submit(&mut context, |s| {
            s.create_ring(3, &info, false);
        });
        assert!(error.is_some(), "{info:?}");
    }
}

#[test]
fn a_ring_that_lies_is_marked_fatal() {
    let (mut context, memory) = context();
    submit(&mut context, |s| {
        s.create_ring(3, &layout(), false);
    });
    memory.store(4, 1000).unwrap();
    assert!(context.poll_ring(3).is_err());
    assert_eq!(memory.load(8), Ok(ring::FATAL));
    assert_eq!(context.poll_ring(3), Err(Error::Dead));
}

#[test]
fn a_ring_may_not_make_rings() {
    let (mut context, memory) = context();
    submit(&mut context, |s| {
        s.create_ring(3, &layout(), false);
    });
    let mut command = Stream::new();
    command.destroy_ring(3);
    push(&memory, &mut 0, &command.bytes);
    assert!(matches!(context.poll_ring(3), Err(Error::Invalid(_))));
}

#[test]
fn each_ring_has_its_own_reply_stream() {
    let (mut context, memory) = context();
    let second = RingInfo { range: range(512, 320), ..layout() };
    let error = submit(&mut context, |s| {
        s.create_ring(3, &layout(), false).create_ring(4, &second, false);
    });
    assert_eq!(error, None);
    // Where each ring's tail and buffer are, and how far its guest has written.
    let mut tails = [(3, 0, 0), (4, 512, 0)];
    let mut send = |context: &mut Context<Recorder, One>, ring: usize, command: Stream| {
        let (id, base, tail) = &mut tails[ring];
        memory.write(*base + 64 + u64::from(*tail), &command.bytes).unwrap();
        *tail += command.bytes.len() as u32;
        memory.store(*base + 4, *tail).unwrap();
        context.poll_ring(*id).unwrap();
    };
    for (ring, at) in [(0, 1024), (1, 2048)] {
        let mut command = Stream::new();
        command.set_reply_stream(range(at, 256));
        send(&mut context, ring, command);
    }
    let mut command = Stream::new();
    command.create_buffer(DEVICE, INFO, 10, true);
    send(&mut context, 0, command);
    assert_eq!(word(&memory, 1024), number::CREATE_BUFFER);
    assert_eq!(word(&memory, 2048), 0);
}

#[test]
fn a_null_vertex_buffer_is_bound_as_none() {
    let (mut context, _) = context();
    let error = submit(&mut context, |s| {
        s.create_command_pool(DEVICE, 4)
            .allocate_command_buffers(DEVICE, 4, &[5], false)
            .begin(5, false)
            .bind_vertex_buffers(5, &[0], &[0]);
    });
    assert_eq!(error, None);
    let bound = Cmd::BindVertexBuffers { first: 0, buffers: vec![0], offsets: vec![0] };
    assert!(matches!(context.driver().calls.last(), Some(Call::Record(_, command)) if *command == bound));
}

#[test]
fn a_wait_for_a_ring_holds_until_its_number() {
    // The head starts just below the wrap of its 32 bits.
    for (seqno, done) in [(u32::MAX - 100, true), (u32::MAX - 101, true), (u32::MAX - 99, false), (100, false)] {
        let (mut context, memory) = context();
        memory.store(0, u32::MAX - 100).unwrap();
        memory.store(4, u32::MAX - 100).unwrap();
        let error = submit(&mut context, |s| {
            s.create_ring(3, &layout(), false);
        });
        assert_eq!(error, None);
        let wait = WaitRingSeqnoMESA { ring: 3, seqno: u64::from(seqno) };
        let mut w = Writer::default();
        w.u32(WaitRingSeqnoMESA::NUMBER);
        w.u32(0);
        Command::WaitRingSeqnoMESA(Box::new(wait)).write(&mut w);
        assert_eq!(context.submit(&w.bytes).is_ok(), done, "{seqno}");
    }
}

#[test]
fn line_rasterization_state_reads_back() {
    // Core 1.4, and the only structure with a number of two bytes.
    let state = VkPipelineRasterizationStateCreateInfo {
        next: vec![VkPipelineRasterizationStateCreateInfoNext::PipelineRasterizationLineStateCreateInfo(Box::new(
            VkPipelineRasterizationLineStateCreateInfo {
                line_stipple_factor: 3,
                line_stipple_pattern: 0xbeef,
                ..Default::default()
            },
        ))],
        line_width: 2.0,
        ..Default::default()
    };
    let mut w = Writer::default();
    state.write(&mut w);
    let mut r = Reader::new(&w.bytes);
    assert_eq!(VkPipelineRasterizationStateCreateInfo::read(&mut r), Ok(state));
    assert!(r.is_empty());
}
