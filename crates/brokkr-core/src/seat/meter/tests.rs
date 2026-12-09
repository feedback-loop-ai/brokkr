use super::*;

#[test]
fn settled_tiers_split_turn_input_from_session_output_and_cache_writes() {
    let input = TokenUsage {
        input_tokens: Some(31),
        cache_read_tokens: Some(12),
        ..TokenUsage::default()
    };
    let settled = TokenUsage {
        output_tokens: Some(9),
        reasoning_output_tokens: Some(4),
        cache_write_tokens: Some(8),
        cache_write_5m_tokens: Some(3),
        cache_write_1h_tokens: Some(5),
        ..TokenUsage::default()
    };
    let usage = TokenUsage {
        input_tokens: input.input_tokens,
        cache_read_tokens: input.cache_read_tokens,
        ..settled.clone()
    };
    for (turn, session, expected) in [(true, false, input), (false, true, settled)] {
        assert_eq!(
            counted(Metering::SettledTiers, turn, session, Some(usage.clone())),
            Some(expected)
        );
    }
}
