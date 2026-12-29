//! Prints the JSON Schemas of the protocol types the frontends share, keyed by
//! type name: those the core writes (`types`) and the params it reads
//! (`params`); and the command manifest (`commands`), each command's params
//! and result a reference to one of those, for scripts/protocol/generate.ts
//! to turn into TypeScript, Kotlin and Go. Run through that script:
//! `cargo run --features schema --example protocol_schema`.

use schemars::generate::SchemaSettings;

fn main() {
    // The core always writes every field it serializes, so describe what it
    // sends rather than what it would accept back.
    let mut generator = SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator();
    // Every type the frontends read. A type one of these refers to joins it on
    // its own, as a definition of its own.
    generator.subschema_for::<meron_core::reply::MessageReply>();
    generator.subschema_for::<meron_core::store::AccountList>();
    generator.subschema_for::<meron_core::parse::Attachment>();
    generator.subschema_for::<meron_core::calendar::MessageInvite>();
    generator.subschema_for::<meron_core::thread_read::ThreadPage>();
    generator.subschema_for::<meron_core::thread_read::PersonPage>();
    generator.subschema_for::<meron_core::thread_list::ThreadList>();
    generator.subschema_for::<meron_core::mail_model::UnreadCounts>();
    generator.subschema_for::<meron_core::calendar::events::CalendarItems>();
    generator.subschema_for::<meron_core::tasks::TaskLists>();
    generator.subschema_for::<meron_core::tasks::TaskPage>();
    generator.subschema_for::<meron_core::mail_model::FolderList>();
    generator.subschema_for::<meron_core::commands::Folders>();
    generator.subschema_for::<meron_core::commands::SyncResult>();
    generator.subschema_for::<meron_core::commands::SendResult>();
    generator.subschema_for::<meron_core::avatar::SenderImage>();
    generator.subschema_for::<meron_core::store::ContactList>();
    generator.subschema_for::<meron_core::store::PeopleList>();
    generator.subschema_for::<meron_core::engine::scheduled::ScheduledList>();
    generator.subschema_for::<meron_core::engine::scheduled::ScheduledContent>();
    generator.subschema_for::<meron_core::mail_model::StarredPage>();
    generator.subschema_for::<meron_core::protocol::DiscoveredMailSettings>();
    generator.subschema_for::<meron_core::tls::CertificateProbe>();
    generator.subschema_for::<meron_core::search_query::SearchFields>();
    generator.subschema_for::<meron_core::search_query::BuiltSearch>();
    generator.subschema_for::<meron_core::store::RuleList>();
    generator.subschema_for::<meron_core::store::RuleSource>();
    generator.subschema_for::<meron_core::store::RuleCount>();
    generator.subschema_for::<meron_core::store::RuleStatus>();
    generator.subschema_for::<meron_core::store::TagCounts>();
    generator.subschema_for::<meron_core::store::TagsSet>();
    generator.subschema_for::<meron_core::store::TagReplacement>();
    generator.subschema_for::<meron_core::backup::BackupExport>();
    generator.subschema_for::<meron_core::backup::BackupImport>();
    generator.subschema_for::<meron_core::protocol::StorageUsage>();
    // Params are what the core reads: a field it defaults may be left out.
    let mut reads = SchemaSettings::draft2020_12()
        .for_deserialize()
        .into_generator();
    let commands: Vec<_> = meron_core::commands::COMMANDS
        .iter()
        .map(|command| {
            serde_json::json!({
                "name": command.name,
                "remote": command.remote.as_str(),
                "params": command.params.map(|params| params(&mut reads)),
                "result": command.result.map(|result| result(&mut generator)),
            })
        })
        .collect();
    let output = serde_json::json!({
        "types": generator.definitions(),
        "params": reads.definitions(),
        "commands": commands,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&output).expect("schemas serialize")
    );
}
