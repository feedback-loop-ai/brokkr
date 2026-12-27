//! The `write_todos` snapshot row as live 1.4.28 turns were reported to write it
//! on stdout. No recording holds it (decision 0173 ruling 11).

use super::rows::STREAM;
use super::{Field::*, Member, RowSpec, Shape, Types};

static TODO_FACTS: Shape = Shape {
    members: &[
        req!("items", Todos, Types::ARRAY),
        ign_req!("revision", Types::INT, "todo list revision counter"),
        req!("source_tool", Word("write_todos"), Types::STR),
    ],
};

static TODO_SNAPSHOT: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        req!("facts", Object(&TODO_FACTS), Types::OBJECT),
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
    ],
};

pub(super) static STDOUT_TODO_ROWS: &[RowSpec] = &[ignored_row!(
    "todo.snapshot.updated",
    "todo_snapshot_updated",
    "",
    &TODO_SNAPSHOT,
    "todo snapshot names no tool call",
)];
