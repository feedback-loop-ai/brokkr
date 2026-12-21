use super::*;

#[test]
fn the_four_launched_kinds_alone_have_a_cold_command_reading() {
    let read: Vec<(AdapterKind, Option<ColdCommand>)> = AdapterKind::ALL
        .iter()
        .map(|&kind| (kind, ColdCommand::of(kind)))
        .collect();
    assert_eq!(
        read,
        [
            (AdapterKind::Claude, Some(ColdCommand::Claude)),
            (AdapterKind::Lanetally, Some(ColdCommand::Lanetally)),
            (AdapterKind::Codex, Some(ColdCommand::Codex)),
            (AdapterKind::Dsh, Some(ColdCommand::Dsh)),
            (AdapterKind::Qoder, None),
            (AdapterKind::Opencode, None),
            (AdapterKind::Agy, None),
            (AdapterKind::Exec, None),
            (AdapterKind::Pi, None),
            (AdapterKind::Grok, None),
            (AdapterKind::Muse, None),
            (AdapterKind::Vibe, None),
        ]
    );
}
