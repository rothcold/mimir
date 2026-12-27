use super::*;
use rothcold_noise_protocol::v1::multi_agent::Activity;

fn activity(items: Vec<Activity>, next: Option<String>) -> Response {
    Response::Activity { items, next }
}

#[test]
fn count_limit_keeps_last_included_cursor_without_consuming_lookahead() -> Result<()> {
    let mut rows: Vec<_> = (1..=20)
        .map(|n| format!(r#"{n} {{"id":"{n}","text":"a: b","at":null}}"#))
        .collect();
    let Response::Activity { items, next } = PAGE.fit(&rows, decode, activity)? else {
        return Err(Error::Storage);
    };
    assert_eq!(items.len(), 20);
    assert!(next.is_none());
    rows.push("21 lookahead".into());
    let Response::Activity { items, next } = PAGE.fit(&rows, decode, activity)? else {
        return Err(Error::Storage);
    };
    assert_eq!(items.len(), 20);
    assert_eq!(next.as_deref(), Some("20"));
    assert_eq!((WORK.count, WORK.bytes), (8, 256 * 1024));
    Ok(())
}

#[test]
fn byte_limit_includes_escaped_json_cursor_commas_and_noise_envelope() -> Result<()> {
    let item = Activity {
        id: "1".into(),
        text: "\n\"é \\".into(),
        at: None,
    };
    let rows = vec![
        format!("1 {}", encode(&item)?),
        format!("2 {}", encode(&item)?),
        "3 lookahead".into(),
    ];
    let expected = Outcome::MultiAgent {
        result: Box::new(activity(vec![item.clone(), item], Some("2".into()))),
    };
    let mut limits = Limits {
        count: 2,
        bytes: encode(&expected)?.len(),
    };
    let exact = limits.fit(&rows, decode, activity)?;
    assert_eq!(
        encode(&Outcome::MultiAgent {
            result: Box::new(exact)
        })?,
        encode(&expected)?
    );
    limits.bytes -= 1;
    let Response::Activity { items, next } = limits.fit(&rows, decode, activity)? else {
        return Err(Error::Storage);
    };
    assert_eq!(items.len(), 1);
    assert_eq!(next.as_deref(), Some("1"));
    limits.bytes = 1;
    assert!(matches!(
        limits.fit(&rows, decode, activity),
        Err(Error::Limit)
    ));
    Ok(())
}
