//! The one flag measured in Rust. The other built-in flags walk the tree, so they ship as
//! bundled Lua scripts; this one only reads its concept's captures.

use crate::flat_tree::NodeId;
use crate::query_index::ConceptName;
use crate::units::FileView;

/// Handlers broad enough to swallow interrupts and exits, such as a bare `except:` or C++
/// `catch (...)`. The query decides broadness, so a language whose only catch form is
/// untyped reports nothing.
pub fn broad_catches(view: &FileView<'_>) -> Vec<NodeId> {
    view.index[ConceptName::BroadCatch].nodes().to_vec()
}
