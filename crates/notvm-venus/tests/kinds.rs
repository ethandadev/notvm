//! Every handle of every command of the bench, replaced by one that does not belong there: an
//! object of another kind, or of the same kind on another device. And what a parent leaves behind.

mod common;

use std::sync::Arc;

use notvm_venus::command::Range;
use notvm_venus::driver::{Call, Recorder};
use notvm_venus::generated::*;
use notvm_venus::handles::Kind;
use notvm_venus::memory::{Plain, Resources, SharedMemory};
use notvm_venus::{Context, Error};

use common::*;

struct One(Arc<Plain>);

impl Resources for One {
    fn get(&self, resource: u32) -> Option<Arc<dyn SharedMemory>> {
        (resource == 1).then(|| self.0.clone() as Arc<dyn SharedMemory>)
    }
}

/// A second device and, for each kind that can be adopted, an object of it.
const OTHER_DEVICE: u64 = 0x200;
const OTHERS: u64 = 0x300;
const ADOPTABLE: [Kind; 14] = [
    Kind::Fence,
    Kind::Semaphore,
    Kind::Image,
    Kind::ImageView,
    Kind::Buffer,
    Kind::DeviceMemory,
    Kind::ShaderModule,
    Kind::Pipeline,
    Kind::PipelineLayout,
    Kind::DescriptorSetLayout,
    Kind::DescriptorSet,
    Kind::DescriptorPool,
    Kind::QueryPool,
    Kind::Queue,
];

fn answer(_: &Command, reply: &mut Reply) -> i32 {
    if let Reply::GetPhysicalDeviceQueueFamilyProperties2(r) = reply {
        if let Some(families) = &mut r.queue_family_properties {
            families.resize(1, Default::default());
        }
    }
    0
}

/// A context that has run `steps`.
fn after(steps: &[Step]) -> Context<Recorder, One> {
    let mut driver = Recorder::default();
    driver.answer = Some(answer);
    let mut context = Context::new(driver, One(Arc::new(Plain::new(64 << 10))));
    context.adopt(OTHER_DEVICE, Kind::Device, 1, 0).expect("a second device");
    for (i, kind) in ADOPTABLE.into_iter().enumerate() {
        context.adopt(OTHERS + i as u64, kind, 2 + i as u64, OTHER_DEVICE).expect("its object");
    }
    let mut reply = notvm_venus::encode::Stream::new();
    reply.set_reply_stream(Range { resource: 1, offset: 0, size: 64 << 10 });
    context.submit(&reply.bytes).expect("a reply stream");
    context.submit(&encode(steps)).expect("the steps before");
    context
}

#[test]
fn no_handle_is_taken_for_another() {
    let mut tried = 0;
    let all = bench(&guest_names(), 1);
    for at in 0..all.len() {
        let mut command = all[at].command.clone();
        let mut handles = Vec::new();
        command
            .handles(&mut |id, kind, _| {
                handles.push((*id, kind));
                Ok(())
            })
            .expect("visits");
        for (nth, &(was, kind)) in handles.iter().enumerate() {
            if was == 0 {
                continue;
            }
            // Of another kind: an instance, or else a device; and of the same kind elsewhere.
            let mut wrong = vec![if kind == Kind::Instance { DEVICE } else { INSTANCE }];
            if let Some(i) = ADOPTABLE.iter().position(|&k| k == kind) {
                wrong.push(OTHERS + i as u64);
            }
            // On another device a command is as good as on this one, unless it names more.
            if kind == Kind::Device && handles.iter().filter(|&&(id, _)| id != 0).count() > 1 {
                wrong.push(OTHER_DEVICE);
            }
            for other in wrong {
                let mut spoilt = all[at].command.clone();
                let mut n = 0;
                spoilt
                    .handles(&mut |id, _, _| {
                        if n == nth {
                            *id = other;
                        }
                        n += 1;
                        Ok(())
                    })
                    .expect("visits");
                let mut context = after(&all[..at]);
                // What a command names may not exist yet at this point, which is as good.
                let step = Step { command: spoilt, reply: all[at].reply };
                let result = context.submit(&encode(std::slice::from_ref(&step)));
                assert!(
                    matches!(result, Err(Error::Handle(_) | Error::Invalid(_))),
                    "{} handle {nth} ({kind:?}) as {other:#x}: {result:?}",
                    step.command.name()
                );
                assert!(context.is_dead());
                tried += 1;
            }
        }
    }
    assert!(tried > 150, "{tried}");
}

#[test]
fn a_parent_takes_its_children_with_it() {
    let steps = bench(&guest_names(), 1);
    let mut context = after(&steps);
    let gone = |context: &Context<Recorder, One>, ids: &[u64]| {
        for &id in ids {
            assert!(context.objects().find(id).is_none(), "{id:#x} is left");
        }
    };
    let destroy = |context: &mut Context<Recorder, One>, command: Command| {
        context.submit(&encode(&[Step { command, reply: false }])).expect("destroyed");
    };

    let command_pool = DestroyCommandPool { device: DEVICE, command_pool: COMMAND_POOL };
    destroy(&mut context, Command::DestroyCommandPool(Box::new(command_pool)));
    gone(&context, &[COMMAND_POOL, COMMAND_BUFFER]);

    let descriptor_pool = DestroyDescriptorPool { device: DEVICE, descriptor_pool: DESCRIPTOR_POOL };
    destroy(&mut context, Command::DestroyDescriptorPool(Box::new(descriptor_pool)));
    gone(&context, &[DESCRIPTOR_POOL, DESCRIPTOR_SET]);

    destroy(&mut context, Command::DestroyDevice(Box::new(DestroyDevice { device: DEVICE })));
    gone(&context, &[DEVICE, QUEUE, FENCE, IMAGE, IMAGE_MEMORY, VIEW, PIPELINE[0], VERTEX_BUFFER, QUERY_POOL]);

    destroy(&mut context, Command::DestroyInstance(Box::new(DestroyInstance { instance: INSTANCE })));
    gone(&context, &[INSTANCE, PHYSICAL]);
    // What is left is the other device and its own.
    assert_eq!(context.objects().len(), 1 + ADOPTABLE.len());
}

/// What a new context with this driver answers to `ask`, after `steps`.
fn answer_to(driver: Recorder, steps: &[Step], ask: &Step) -> Reply {
    let memory = Arc::new(Plain::new(64 << 10));
    let mut context = Context::new(driver, One(memory.clone()));
    // Setting the reply stream again starts the replies at its beginning.
    let mut stream = notvm_venus::encode::Stream::new();
    stream.set_reply_stream(Range { resource: 1, offset: 0, size: 64 << 10 });
    context.submit(&stream.bytes).expect("a reply stream");
    context.submit(&encode(steps)).expect("the steps before");
    context.submit(&stream.bytes).expect("the reply stream again");
    context.submit(&encode(std::slice::from_ref(ask))).expect("the command");
    let mut written = vec![0; 4096];
    memory.read(0, &mut written).expect("the reply");
    let mut r = notvm_venus::wire::Reader::new(&written);
    assert_eq!(r.u32(), Ok(ask.command.number()));
    r.next_command();
    Reply::read(ask.command.number(), &mut r).expect("a reply").expect("a known one")
}

#[test]
fn a_group_is_told_the_id_the_guest_gave_its_device() {
    // Mesa asks with ids of 0, before and after it has named the physical devices.
    let ask = Step {
        command: Command::EnumeratePhysicalDeviceGroups(Box::new(EnumeratePhysicalDeviceGroups {
            instance: INSTANCE,
            physical_device_group_count: 1,
            physical_device_group_properties: Some(1),
            physical_device_group_properties_asked: vec![VkPhysicalDeviceGroupProperties {
                physical_devices: vec![0; 32],
                ..Default::default()
            }],
        })),
        reply: true,
    };
    let steps = bench(&guest_names(), 1);
    let named = 1 + steps
        .iter()
        .rposition(|step| matches!(step.command, Command::EnumeratePhysicalDevices(_)))
        .expect("an enumeration");
    let created = 1 + steps
        .iter()
        .position(|step| matches!(step.command, Command::CreateInstance(_)))
        .expect("an instance");
    for (before, expected) in [(created, -3), (named, 0)] {
        let Reply::EnumeratePhysicalDeviceGroups(reply) = answer_to(Recorder::default(), &steps[..before], &ask)
        else {
            panic!("another reply");
        };
        assert_eq!(reply.ret, expected);
        if expected == 0 {
            let groups = reply.physical_device_group_properties.expect("groups");
            assert_eq!(groups[0].physical_devices[0], PHYSICAL);
        }
    }
}

#[test]
fn a_set_named_twice_is_freed_once() {
    let steps = bench(&guest_names(), 1);
    let allocated = 1 + steps
        .iter()
        .position(|step| matches!(step.command, Command::AllocateDescriptorSets(_)))
        .expect("an allocation");
    let mut context = after(&steps[..allocated]);
    let free = Step {
        command: Command::FreeDescriptorSets(Box::new(FreeDescriptorSets {
            device: DEVICE,
            descriptor_pool: DESCRIPTOR_POOL,
            descriptor_set_count: 3,
            descriptor_sets: vec![DESCRIPTOR_SET, 0, DESCRIPTOR_SET],
        })),
        reply: false,
    };
    context.submit(&encode(&[free])).expect("freed");
    let Some(Call::Command(command)) = context.driver().calls.last() else { panic!("no call") };
    let Command::FreeDescriptorSets(c) = &**command else { panic!("{}", command.name()) };
    assert_eq!((c.descriptor_set_count, c.descriptor_sets.len()), (1, 1));
}

#[test]
fn a_pipeline_that_fails_is_reported_and_the_other_stays() {
    let steps = bench(&guest_names(), 1);
    let at = steps
        .iter()
        .position(|step| matches!(step.command, Command::CreateGraphicsPipelines(_)))
        .expect("a pipeline");
    let mut command = steps[at].command.clone();
    let Command::CreateGraphicsPipelines(c) = &mut command else { unreachable!() };
    let info = c.create_infos[0].clone();
    c.create_infos = vec![info.clone(), info];
    c.create_info_count = 2;
    c.pipelines = PIPELINE.to_vec();
    let mut driver = Recorder::default();
    driver.fail_last_of_many = Some(-2);
    let ask = Step { command, reply: true };
    let Reply::CreateGraphicsPipelines(reply) = answer_to(driver, &steps[..at], &ask) else { panic!("another") };
    assert_eq!((reply.ret, reply.pipelines), (-2, vec![PIPELINE[0], 0]));
}

#[test]
fn the_queries_of_peer_memory_and_of_an_image_modifier_reach_the_driver() {
    let steps = bench(&guest_names(), 1);
    let created = 1 + steps
        .iter()
        .position(|step| matches!(step.command, Command::CreateImage(_)))
        .expect("an image");
    let mut context = after(&steps[..created]);
    let asks = [
        Command::GetDeviceGroupPeerMemoryFeatures(Box::new(GetDeviceGroupPeerMemoryFeatures {
            device: DEVICE,
            ..Default::default()
        })),
        Command::GetImageDrmFormatModifierPropertiesEXT(Box::new(GetImageDrmFormatModifierPropertiesEXT {
            device: DEVICE,
            image: IMAGE,
            ..Default::default()
        })),
    ];
    for command in asks {
        let name = command.name();
        context.submit(&encode(&[Step { command, reply: true }])).expect(name);
        let Some(Call::Command(seen)) = context.driver().calls.last() else { panic!("no call") };
        assert_eq!(seen.name(), name);
    }
}
