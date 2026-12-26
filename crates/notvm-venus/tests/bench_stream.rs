//! The whole bench program's stream, from the instance to the copy of the picture: what the
//! driver is asked, one call after another, and what the guest is answered.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use notvm_venus::codec::Writer;
use notvm_venus::command::Range;
use notvm_venus::driver::{BufferInfo, Call, Cmd, Recorder};
use notvm_venus::encode::Stream;
use notvm_venus::generated::{Command, Reply};
use notvm_venus::memory::{Plain, Resources, SharedMemory};
use notvm_venus::wire::Reader;
use notvm_venus::Context;

use common::*;

struct One(Arc<Plain>);

impl Resources for One {
    fn get(&self, resource: u32) -> Option<Arc<dyn SharedMemory>> {
        (resource == 1).then(|| self.0.clone() as Arc<dyn SharedMemory>)
    }
}

/// What a driver with one queue family would say.
fn answer(_: &Command, reply: &mut Reply) -> i32 {
    match reply {
        Reply::EnumerateInstanceVersion(r) => r.api_version = (1 << 22) | (3 << 12),
        Reply::GetPhysicalDeviceProperties2(r) => r.properties.properties.api_version = 0x40_3000,
        Reply::GetPhysicalDeviceQueueFamilyProperties2(r) => {
            if let Some(families) = &mut r.queue_family_properties {
                families.resize(1, Default::default());
                families[0].queue_family_properties.queue_count = 1;
            }
        }
        Reply::GetPhysicalDeviceMemoryProperties2(r) => r.memory_properties.memory_properties.memory_type_count = 2,
        Reply::GetBufferMemoryRequirements2(r) => r.memory_requirements.memory_requirements.memory_type_bits = 2,
        Reply::GetQueryPoolResults(r) => r.data = Some((0..16).collect()),
        _ => {}
    }
    0
}

/// The calls a [`Recorder`] should have had, and the handles it gave, by the guest's ids.
struct Expected {
    calls: Vec<Call>,
    handles: HashMap<u64, u64>,
}

fn expect(steps: usize, draws: u64) -> Expected {
    // What the driver gives out: its own counter, in the order of creation.
    let mut handles = HashMap::from([(0, 0), (PHYSICAL, 0x0d15_0000), (QUEUE, 0x0c00_0000)]);
    let made = [
        INSTANCE,
        DEVICE,
        FENCE,
        IMAGE,
        IMAGE_MEMORY,
        VIEW,
        SET_LAYOUT,
        PIPELINE_LAYOUT,
        VERTEX_MODULE,
        FRAGMENT_MODULE[0],
        PIPELINE[0],
        FRAGMENT_MODULE[1],
        PIPELINE[1],
        VERTEX_BUFFER,
        VERTEX_MEMORY,
        UNIFORM_BUFFER,
        UNIFORM_MEMORY,
        DESCRIPTOR_POOL,
        DESCRIPTOR_SET,
        COMMAND_POOL,
        COMMAND_BUFFER,
        QUERY_POOL,
        READBACK_BUFFER,
        READBACK_MEMORY,
    ];
    for (i, id) in made.into_iter().enumerate() {
        handles.insert(id, 0x1001 + i as u64);
    }
    let of = |id: u64| handles[&id];
    let names = Names { of: &of, new: &|_| 0 };
    let mut calls = Vec::new();
    for step in bench(&names, draws) {
        // Through the wire and back, which gives fixed arrays the length that they are sent with.
        let mut w = Writer::default();
        step.command.write(&mut w);
        let mut r = Reader::new(&w.bytes);
        let mut command = Command::read(step.command.number(), &mut r).expect("its own bytes").expect("known");
        let scope = command.scope();
        let creates = command.creates().is_some();
        let recorded = command.name().starts_with("vkCmd");
        let call = match &mut command {
            // Answered by the context itself.
            Command::EnumeratePhysicalDevices(_) => Call::PhysicalDevices(of(INSTANCE)),
            Command::GetDeviceQueue2(_) => Call::Queue(of(DEVICE), of(QUEUE)),
            Command::CreateBuffer(c) => {
                let info = &c.create_info;
                let info = BufferInfo { flags: 0, size: info.size, usage: info.usage, sharing_mode: 0 };
                Call::CreateBuffer(0, info)
            }
            Command::CreateCommandPool(_) => Call::CreateCommandPool(0),
            Command::AllocateCommandBuffers(_) => Call::Allocate(vec![of(COMMAND_BUFFER)]),
            Command::BeginCommandBuffer(c) => Call::Begin(c.command_buffer),
            Command::EndCommandBuffer(c) => Call::End(c.command_buffer),
            Command::CreateGraphicsPipelines(c) => {
                c.pipelines = vec![0];
                Call::CreateMany(vec![0], Box::new(command))
            }
            Command::AllocateDescriptorSets(c) => {
                c.descriptor_sets = vec![0];
                Call::CreateMany(vec![0], Box::new(command))
            }
            Command::CmdBindPipeline(c) => {
                Call::Record(c.command_buffer, Cmd::BindPipeline { bind_point: 0, pipeline: c.pipeline })
            }
            Command::CmdBindVertexBuffers(c) => Call::Record(
                c.command_buffer,
                Cmd::BindVertexBuffers { first: 0, buffers: c.buffers.clone(), offsets: c.offsets.clone() },
            ),
            Command::CmdBindDescriptorSets(c) => Call::Record(
                c.command_buffer,
                Cmd::BindDescriptorSets {
                    bind_point: 0,
                    layout: c.layout,
                    first: 0,
                    sets: c.descriptor_sets.clone(),
                    dynamic_offsets: c.dynamic_offsets.clone(),
                },
            ),
            Command::CmdPushConstants(c) => Call::Record(
                c.command_buffer,
                Cmd::PushConstants { layout: c.layout, stages: 1, offset: 0, data: c.values.clone() },
            ),
            Command::CmdDraw(c) => Call::Record(
                c.command_buffer,
                Cmd::Draw { vertex_count: 3, instance_count: 1, first_vertex: 0, first_instance: 0 },
            ),
            Command::WaitForFences(c) => {
                // The context does not let the driver wait.
                c.timeout = 0;
                Call::Command(Box::new(command))
            }
            _ if recorded => {
                let Some((_, buffer)) = scope else { unreachable!() };
                Call::Record(buffer, Cmd::Other(Box::new(command)))
            }
            _ if creates => Call::Create(0, Box::new(command)),
            _ => Call::Command(Box::new(command)),
        };
        calls.push(call);
    }
    assert!(calls.len() <= steps);
    // The handles in the calls that make things.
    let mut next = 0;
    for call in &mut calls {
        match call {
            Call::Create(handle, _) | Call::CreateBuffer(handle, _) | Call::CreateCommandPool(handle) => {
                *handle = 0x1001 + next;
                next += 1;
            }
            Call::CreateMany(handles, _) => {
                *handles = vec![0x1001 + next];
                next += 1;
            }
            Call::Allocate(_) => next += 1,
            _ => {}
        }
    }
    Expected { calls, handles }
}

#[test]
fn the_whole_bench() {
    const DRAWS: u64 = 2000;
    let memory = Arc::new(Plain::new(64 << 10));
    let mut driver = Recorder::default();
    driver.answer = Some(answer);
    let mut context = Context::new(driver, One(memory.clone()));
    let mut first = Stream::new();
    first.set_reply_stream(Range { resource: 1, offset: 0, size: 64 << 10 });
    context.submit(&first.bytes).expect("a reply stream");

    let steps = bench(&guest_names(), DRAWS);
    let bytes = encode(&steps);
    context.submit(&bytes).expect("the bench");

    let expected = expect(steps.len(), DRAWS);
    let calls = &context.driver().calls;
    for (i, (got, want)) in calls.iter().zip(&expected.calls).enumerate() {
        assert_eq!(got, want, "call {i}");
    }
    assert_eq!(calls.len(), expected.calls.len());

    // The replies, in order.
    let mut written = vec![0; 64 << 10];
    memory.read(0, &mut written).expect("replies");
    let mut r = Reader::new(&written);
    let mut answered = 0;
    for step in steps.iter().filter(|step| step.reply) {
        let number = r.u32().expect("a number");
        assert_eq!(number, step.command.number(), "reply to {}", step.command.name());
        r.next_command();
        let reply = Reply::read(number, &mut r).expect("a reply").expect("a known number");
        check(step, &reply);
        answered += 1;
    }
    assert_eq!(answered, steps.iter().filter(|step| step.reply).count());
    assert!(answered >= 50, "{answered}");
    // Nothing after the last one.
    assert_eq!(r.u32(), Ok(0));
}

/// What each reply must say.
fn check(step: &Step, reply: &Reply) {
    let name = step.command.name();
    match (&step.command, reply) {
        (Command::EnumerateInstanceVersion(_), Reply::EnumerateInstanceVersion(r)) => {
            assert_eq!((r.ret, r.api_version), (0, 0x40_3000));
        }
        (Command::EnumeratePhysicalDevices(c), Reply::EnumeratePhysicalDevices(r)) => {
            assert_eq!((r.ret, r.physical_device_count), (0, 1));
            assert_eq!(r.physical_devices, c.physical_devices.map(|_| vec![PHYSICAL]));
        }
        (_, Reply::GetPhysicalDeviceProperties2(r)) => {
            assert_eq!(r.properties.properties.api_version, 0x40_3000);
            assert_eq!(r.properties.next.len(), 1);
        }
        (_, Reply::GetPhysicalDeviceQueueFamilyProperties2(r)) => {
            let families = r.queue_family_properties.as_ref().expect("families");
            assert_eq!(families.len(), 1);
            assert_eq!(families[0].queue_family_properties.queue_count, 1);
        }
        (_, Reply::GetPhysicalDeviceMemoryProperties2(r)) => {
            assert_eq!(r.memory_properties.memory_properties.memory_type_count, 2);
            assert_eq!(r.memory_properties.memory_properties.memory_types.len(), 32);
        }
        (_, Reply::GetBufferMemoryRequirements2(r)) => {
            assert_eq!(r.memory_requirements.memory_requirements.memory_type_bits, 2);
        }
        (_, Reply::GetQueryPoolResults(r)) => assert_eq!(r.data, Some((0..16).collect::<Vec<u8>>()), "{name}"),
        (_, Reply::CreateGraphicsPipelines(r)) => assert_eq!((r.ret, r.pipelines.len()), (0, 1)),
        (_, Reply::AllocateDescriptorSets(r)) => assert_eq!(r.descriptor_sets, vec![DESCRIPTOR_SET]),
        (_, Reply::AllocateCommandBuffers(r)) => assert_eq!(r.command_buffers, vec![COMMAND_BUFFER]),
        _ => {
            // A command that makes something answers with success and the guest's own id; every
            // other with success and nothing that the guest did not send.
            let mut wanted = step.command.reply();
            wanted.set_result(0);
            let mut bytes = (Writer::default(), Writer::default());
            wanted.write(&mut bytes.0);
            reply.write(&mut bytes.1);
            assert_eq!(bytes.0.bytes, bytes.1.bytes, "{name}");
            if let Some((kind, id)) = step.command.creates() {
                assert_ne!(id, 0, "{kind:?}");
            }
        }
    }
}
