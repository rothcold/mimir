//! Native multi-agent projections. Routing and authorization remain server decisions.
#[derive(uniffi::Record)]
pub struct ConversationOrder {
    pub id: String,
    pub activity: String,
    pub pinned: bool,
    pub hidden: bool,
}

/// Apply only after collecting every cursor page. Hidden DMs remain addressable by ID.
#[uniffi::export]
pub fn visible_conversations(mut rows: Vec<ConversationOrder>) -> Vec<String> {
    rows.retain(|row| !row.hidden);
    rows.sort_by_key(|row| {
        std::cmp::Reverse((row.pinned, row.activity.parse::<u64>().unwrap_or(0)))
    });
    rows.into_iter().map(|row| row.id).collect()
}

#[derive(uniffi::Enum, Debug, PartialEq)]
pub enum AutomaticSend {
    ReadOnly,
    Direct,
    Decide,
    NeedsMention,
}

/// Input contains only effective participants. Offline is not an absence of capability.
#[uniffi::export]
pub fn automatic_send(deciders: Vec<bool>) -> AutomaticSend {
    match deciders.as_slice() {
        [] => AutomaticSend::ReadOnly,
        [_] => AutomaticSend::Direct,
        group if group.contains(&true) => AutomaticSend::Decide,
        _ => AutomaticSend::NeedsMention,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_dms_precede_numeric_activity_hidden_dms_stay_out() {
        let rows = [
            ("9", false, false),
            ("11", false, false),
            ("1", true, false),
            ("2", true, true),
        ]
        .map(|(id, pinned, hidden)| ConversationOrder {
            id: id.into(),
            activity: id.into(),
            pinned,
            hidden,
        });
        assert_eq!(visible_conversations(rows.into()), ["1", "11", "9"]);
    }

    #[test]
    fn automatic_send_uses_effective_members_not_default_or_presence() {
        assert_eq!(automatic_send(vec![]), AutomaticSend::ReadOnly);
        assert_eq!(automatic_send(vec![false]), AutomaticSend::Direct);
        assert_eq!(
            automatic_send(vec![false, false]),
            AutomaticSend::NeedsMention
        );
        assert_eq!(automatic_send(vec![false, true]), AutomaticSend::Decide);
    }
}
