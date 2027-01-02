//! Large file trees that show only the rows on screen.
//!
//! Translated to Rust from `packages/path-store` of Pierre
//! (<https://github.com/pierrecomputer/pierre>, commit
//! c31665f42552237377efec6897d37cef8c83d812), Copyright Pierre Computer
//! Company, under the Apache License 2.0. See `LICENSES/` for the license and
//! for the notice of `@headless-tree/core`, which Pierre's store builds on.
//!
//! Changed from the original:
//! - Paths are bytes, because Git's are, and files carry a typed value.
//! - A file and a folder of one name can stand side by side, as they do in a
//!   change that replaces one by the other. Pierre refuses that.
//! - [`Order::AsGiven`] keeps siblings in the order they arrived. It stands in
//!   for Pierre's custom comparators.
//! - A change answers how many rows it added. Pierre's event listeners, page
//!   scheduler, timing hooks, slot cleanup and browser parts are left out.
//! - Each node keeps its own place among its siblings, and paths are put
//!   together when asked for, so neither needs a lookup table.
mod build;
mod change;
mod folder;
mod load;
mod names;
mod rows;
mod tree;

pub use change::{Collision, Moved};
pub use load::{LoadState, LoadTicket};
pub use rows::{Ancestor, Context, Row, RowKind};
pub use tree::{Entry, Expansion, NodeId, Options, Order, Tree, TreeError};
