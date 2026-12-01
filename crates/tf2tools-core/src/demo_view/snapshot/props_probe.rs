//! A measurement, not a gate: which prop classes a real demo sends, and which of their props.
//! Run with `--ignored --nocapture` and TF2TOOLS_DEMO set to a .dem.

use std::collections::{BTreeMap, BTreeSet};

use tf_demo_parser::demo::data::DemoTick;
use tf_demo_parser::demo::message::Message;
use tf_demo_parser::demo::message::packetentities::UpdateType;
use tf_demo_parser::demo::packet::stringtable::StringTableEntry;
use tf_demo_parser::demo::parser::MessageHandler;
use tf_demo_parser::demo::parser::handler::BorrowMessageHandler;
use tf_demo_parser::demo::sendprop::SendPropIdentifier;
use tf_demo_parser::{Demo, DemoParser, MessageType, ParserState};

const SKIN: SendPropIdentifier = SendPropIdentifier::new("DT_BaseAnimating", "m_nSkin");
const EFFECTS: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_fEffects");
const ATTACHMENT: SendPropIdentifier =
    SendPropIdentifier::new("DT_BaseEntity", "m_iParentAttachment");
const PARENT: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "moveparent");
const MODEL: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_nModelIndex");
const ORIGIN: SendPropIdentifier = SendPropIdentifier::new("DT_BaseEntity", "m_vecOrigin");

#[derive(Default, Debug)]
struct Tally {
    entities: BTreeSet<u32>,
    enters: usize,
    leaves: usize,
    deletes: usize,
    sends_skin: usize,
    sends_effects: usize,
    nodraw: usize,
    parented: usize,
    attached: usize,
    // Every distinct m_fEffects value an Enter sent.
    effects_values: BTreeSet<i64>,
    // The largest |coordinate| a parented prop's own origin had: small means parent-local.
    parented_origin_max: f32,
    models: BTreeSet<String>,
}

#[derive(Default)]
struct Probe {
    precache: BTreeMap<usize, String>,
    classes: BTreeMap<String, Tally>,
    removed: usize,
}

impl MessageHandler for Probe {
    type Output = Probe;

    fn does_handle(message_type: MessageType) -> bool {
        matches!(message_type, MessageType::PacketEntities)
    }

    fn handle_message(&mut self, message: &Message, _tick: DemoTick, state: &ParserState) {
        let Message::PacketEntities(packet) = message else {
            return;
        };
        self.removed += packet.removed_entities.len();
        for entity in &packet.entities {
            let Some(class) = state.server_classes.get(usize::from(entity.server_class)) else {
                continue;
            };
            if !class.name.as_str().contains("Prop") {
                continue;
            }
            let t = self
                .classes
                .entry(class.name.as_str().to_owned())
                .or_default();
            t.entities.insert(u32::from(entity.entity_index));
            match entity.update_type {
                UpdateType::Enter => t.enters += 1,
                UpdateType::Leave => t.leaves += 1,
                UpdateType::Delete => t.deletes += 1,
                UpdateType::Delta => {}
            }
            if entity.update_type != UpdateType::Enter {
                continue;
            }
            let props: Vec<_> = entity.props(state).collect();
            let int = |id: SendPropIdentifier| {
                props
                    .iter()
                    .find(|p| p.identifier == id)
                    .and_then(|p| i64::try_from(&p.value).ok())
            };
            if int(SKIN).is_some() {
                t.sends_skin += 1;
            }
            if let Some(effects) = int(EFFECTS) {
                t.sends_effects += 1;
                t.nodraw += usize::from(effects & 0x20 != 0);
                t.effects_values.insert(effects);
            }
            if int(ATTACHMENT).is_some_and(|a| a != 0) {
                t.attached += 1;
            }
            if int(PARENT).is_some_and(|p| p != (1 << 21) - 1) {
                t.parented += 1;
                let origin = props.iter().find(|p| p.identifier == ORIGIN);
                if let Some(v) = origin
                    .and_then(|p| tf_demo_parser::demo::vector::Vector::try_from(&p.value).ok())
                {
                    t.parented_origin_max = t
                        .parented_origin_max
                        .max(v.x.abs())
                        .max(v.y.abs())
                        .max(v.z.abs());
                }
            }
            let model = int(MODEL).and_then(|m| usize::try_from(m).ok());
            if let Some(name) = model.and_then(|m| self.precache.get(&m)) {
                t.models.insert(name.clone());
            }
        }
    }

    fn handle_string_entry(
        &mut self,
        table: &str,
        index: usize,
        entry: &StringTableEntry,
        _state: &ParserState,
    ) {
        if table == "modelprecache"
            && let Some(text) = entry.text.as_deref()
        {
            self.precache.insert(index, text.to_owned());
        }
    }

    fn into_output(self, _state: &ParserState) -> Probe {
        self
    }
}

impl BorrowMessageHandler for Probe {
    fn borrow_output(&self, _state: &ParserState) -> &Probe {
        self
    }
}

#[test]
#[ignore = "needs TF2TOOLS_DEMO set to a .dem"]
fn which_prop_classes_a_real_demo_sends() {
    let path = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO");
    let bytes = std::fs::read(&path).expect("the demo");
    let demo = Demo::new(&bytes);
    let (header, probe) = DemoParser::new_with_analyser(demo.get_stream(), Probe::default())
        .parse()
        .expect("a parse");
    println!(
        "{path}: map {}, client {:?}, {} removed ids",
        header.map, header.nick, probe.removed
    );
    for (class, t) in &probe.classes {
        println!(
            "{class}: {} entities, enters {} leaves {} deletes {}, skin sent {} effects sent {} nodraw {}, parented {} (origin max {:.1}) attached {}",
            t.entities.len(),
            t.enters,
            t.leaves,
            t.deletes,
            t.sends_skin,
            t.sends_effects,
            t.nodraw,
            t.parented,
            t.parented_origin_max,
            t.attached
        );
        println!("    effects values {:x?}", t.effects_values);
        for model in &t.models {
            println!("    {model}");
        }
    }
    for class in ["CPhysicsProp", "CPhysicsPropMultiplayer"] {
        let seen = probe
            .classes
            .get(class)
            .is_some_and(|t| !t.entities.is_empty());
        println!(
            "{class}: {}",
            if seen {
                "present"
            } else {
                "ABSENT in this demo"
            }
        );
    }
    let dynamic = probe
        .classes
        .get("CDynamicProp")
        .expect("CDynamicProp is sent");
    assert!(
        dynamic.sends_skin > 0 && dynamic.sends_effects > 0,
        "{dynamic:?}"
    );
    for (class, t) in &probe.classes {
        assert!(
            t.effects_values.iter().all(|e| (0..0x400).contains(e)),
            "{class}: {:x?}",
            t.effects_values
        );
        assert!(
            t.parented_origin_max <= 1000.,
            "{class}: parented origin {}",
            t.parented_origin_max
        );
    }
}

#[test]
#[ignore = "needs TF2TOOLS_DEMO set to a .dem"]
fn read_demo_tracks_baseline() {
    let path = std::path::PathBuf::from(std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO"));
    let mut best = f64::MAX;
    for _ in 0..3 {
        let started = std::time::Instant::now();
        crate::read_demo_tracks(&path, &std::sync::atomic::AtomicBool::new(false)).expect("tracks");
        best = best.min(started.elapsed().as_secs_f64());
    }
    println!("read_demo_tracks best of 3: {best:.3} s");
}
