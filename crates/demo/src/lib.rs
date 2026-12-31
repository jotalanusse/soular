//! Readers for Deadlock demo frames, packet messages and the game state they describe.
//!
//! [`Demo::open`] reads metadata and leaves the input at the first frame. Borrow [`Demo::info`] before moving the demo into the reader that fits the question.
//!
//! # Find the first hero death message
//!
//! ```no_run
//! use soular_demo::Demo;
//! use soular_demo::events::MessageSelection;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let demo = Demo::open("match.dem")?;
//! let selection = MessageSelection::new(["CCitadelUserMsg_HeroKilled"])?;
//! let mut reader = demo.into_event_reader(selection);
//! if let Some(event) = reader.next_event()? {
//!     println!("{} at tick {}", event.event.type_name(), event.tick);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Choose a reader
//!
//! - [`Demo::into_frame_reader`] exposes container commands, including full packet snapshots.
//! - [`Demo::into_message_reader`] visits packet messages. Read headers first and request the body only for matching messages.
//! - [`Demo::into_string_table_reader`] applies table updates and exposes changed rows.
//! - [`Demo::into_entity_reader`] also maintains entity state. Restrict field decoding with [`entities::ClassFilter`].
//! - [`Demo::into_event_reader`] decodes selected messages with string tables. Use [`messages::MessageSource::with_events`] on an entity reader to look up entities at each event.
//!
//! A [`seek`](messages::MessageSource::seek) finishes the requested tick. Subsequent messages belong to later ticks. To see an event on the requested tick, read forward from an earlier point.

mod decode;
mod demo;
mod error;
mod info;

/// Entity state, schemas, field values and change tracking.
pub mod entities;
/// Selected protobuf messages and legacy game events with packet ticks.
pub mod events;
/// Container commands, limits and frame navigation.
pub mod frames;
/// Typed identifiers and ticks shared by the readers.
pub mod ids;
/// Packet messages and the operations common to stateful readers.
pub mod messages;
/// Protobuf wire values and decoding.
pub mod protobuf;
/// Versioned message definitions and dispatch.
pub mod protos;
/// String tables, snapshots and typed row readers.
pub mod tables;

pub use demo::Demo;
pub use error::DemoError;
pub use info::{DecodedServerInfo, DemoInfo, Playback, ServerInfo, decode_server_info};
