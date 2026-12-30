//! Events: what one system tells others, such as `Damage`.

use std::marker::PhantomData;

use bevy_ecs::{
    message::{Message, MessageIterator, MessageReader, MessageRegistry, MessageWriter, Messages},
    prelude::*,
    system::SystemParam,
};

/// Something that happened, and that other systems may want to know. Write `#[derive(Event)]` above
/// a struct, send it with [`EventWriter`] and read it with [`EventReader`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an event",
    label = "this type can't be sent or read as an event",
    note = "write `#[derive(Event)]` above `struct {Self}`"
)]
pub trait Event: Message {}

/// Makes room for an event the first time that a system asks for it, so that a game doesn't have to
/// list its events.
#[doc(hidden)]
pub struct Known<E>(PhantomData<E>);

impl<E: Event> FromWorld for Known<E> {
    fn from_world(world: &mut World) -> Self {
        if !world.contains_resource::<Messages<E>>() {
            MessageRegistry::register_message::<E>(world);
        }
        Self(PhantomData)
    }
}

/// Reads events. Every system sees each event once, in this frame or the next.
///
/// ```
/// # use maximus::prelude::*;
/// #[derive(Event)]
/// struct Scored { points: u32 }
///
/// fn show(mut scored: EventReader<Scored>) {
///     for event in scored.read() {
///         println!("+{}", event.points);
///     }
/// }
/// # Game::new("test").on_update(show).advance(0.1);
/// ```
#[derive(SystemParam)]
pub struct EventReader<'w, 's, E: Event> {
    reader: MessageReader<'w, 's, E>,
    _known: Local<'s, Known<E>>,
}

impl<E: Event> EventReader<'_, '_, E> {
    /// The events that this system has not seen yet, the oldest first.
    pub fn read(&mut self) -> MessageIterator<'_, E> {
        self.reader.read()
    }

    /// True if there are none that this system has not seen yet.
    pub fn is_empty(&self) -> bool {
        self.reader.is_empty()
    }
}

/// Sends events, which any number of systems can read.
///
/// ```
/// # use maximus::prelude::*;
/// #[derive(Event)]
/// struct Scored { points: u32 }
///
/// fn score(mut scored: EventWriter<Scored>) {
///     scored.send(Scored { points: 10 });
/// }
/// # Game::new("test").on_update(score).advance(0.1);
/// ```
#[derive(SystemParam)]
pub struct EventWriter<'w, 's, E: Event> {
    writer: MessageWriter<'w, E>,
    _known: Local<'s, Known<E>>,
}

impl<E: Event> EventWriter<'_, '_, E> {
    pub fn send(&mut self, event: E) {
        self.writer.write(event);
    }
}
