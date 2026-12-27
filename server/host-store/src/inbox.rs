use crate::{
    DeviceScope, Result, Store,
    directory::{check_thread, record_activity},
    limit,
};
use postgres::Transaction;
use pulldown_cmark::{Event, Options, Parser, TagEnd};
use rothcold_noise_protocol::v1::Notification;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

impl Store {
    pub fn inbox(
        &mut self,
        scope: &DeviceScope,
        after: i64,
        amount: u16,
    ) -> Result<Vec<(i64, Notification)>> {
        self.with_device(scope, |tx| {
            Ok(tx.query("SELECT n.seq,n.request,n.unread,n.preview,t.chat,c.channel,c.title FROM host_inbox n JOIN host_turns t ON t.id=n.request JOIN host_threads c ON c.id=t.chat WHERE ($1::bigint=0 OR n.seq<$1) ORDER BY n.seq DESC LIMIT $2", &[&after,&limit(amount)])?.into_iter().map(|r| (r.get("seq"), Notification { request: r.get::<_, Uuid>("request").to_string(), chat: r.get::<_, Uuid>("chat").to_string(), channel: r.get("channel"), unread: r.get("unread"), title: r.get("title"), preview: r.get("preview") })).collect())
        })
    }
    pub fn read_reply(&mut self, scope: &DeviceScope, chat: Uuid, turn: Uuid) -> Result<()> {
        self.with_device(scope, |tx| {
            tx.execute("UPDATE host_inbox n SET unread=false FROM host_turns t WHERE n.request=t.id AND t.chat=$1 AND t.id=$2 AND n.unread", &[&chat,&turn])?;
            Ok(())
        })
    }
    pub fn read_thread(&mut self, scope: &DeviceScope, chat: Uuid) -> Result<()> {
        self.with_device(scope, |tx| {
            check_thread(tx, chat, false)?;
            tx.execute("UPDATE host_inbox n SET unread=false FROM host_turns t WHERE n.request=t.id AND t.chat=$1 AND n.unread", &[&chat])?;
            Ok(())
        })
    }
}

pub(crate) fn notify(tx: &mut Transaction<'_>, chat: Uuid, id: Uuid, markdown: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO host_inbox(request,preview) VALUES($1,$2)",
        &[&id, &preview(markdown)],
    )?;
    record_activity(tx, chat)
}

pub(crate) fn preview(markdown: &str) -> String {
    let mut visible = String::new();
    let options = Options::ENABLE_GFM
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                visible.push_str(&text)
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock
                | TagEnd::Item
                | TagEnd::TableCell
                | TagEnd::TableRow,
            ) => visible.push(' '),
            _ => (),
        }
    }
    let text = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.graphemes(true).count() <= 140 && text.len() <= 4096 {
        return text;
    }
    let mut output = String::new();
    for grapheme in text.graphemes(true).take(140) {
        if output.len() + grapheme.len() > 4093 {
            break;
        }
        output.push_str(grapheme);
    }
    output.push('…');
    output
}
