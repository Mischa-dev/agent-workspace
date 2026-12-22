//! A file source's file brought in as a page or a sheet, and a copy of a
//! page or sheet sent out to one (`file_source_import`, `file_source_send`).
//!
//! Both are transfers, not a sync: what is made here is a copy of the file
//! as it was read, and what is put there is a copy of the page or sheet as
//! it read then. Neither follows the other afterwards, and nothing here
//! says it does.
//!
//! | | Reads | Makes |
//! |---|---|---|
//! | In, as a page | Markdown or plain text, Word (.docx) | A page, with what the file held that a page can't said in `setAside` |
//! | In, as a sheet | Excel (.xlsx), CSV | A sheet |
//! | Out, a page | The page as its reader sees it | A Word file, or Markdown |
//! | Out, a sheet | The sheet as it is | An Excel file, or one tab as CSV |
//!
//! What a file is comes from its name, then from the kind the source says
//! it is. A source that keeps documents of its own kind answers them as
//! one of these (its `content` call converts), so no store's format is
//! named here.
//!
//! No transaction is held while the source is called: what the caller may
//! do is read before the call and read again after it.

use std::borrow::Cow;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::files::{CallError, FileItem, FileKind, MAX_PUT_BYTES, usable};
use crate::{
    access::sharing::ThingKind,
    ops::{
        ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
    page_docs::transfer::{self as pages, PageFile},
    sheets::transfer::{self as sheet_files, Format as SheetFile},
    spaces::moving::{Audience, audience_of, may_put_in},
    template_library::ops::{joined, makes, source_of},
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<FileSourceImport>().add::<FileSourceSend>();
}

/// What a file becomes here, and what a copy is sent of.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schemars(rename = "FileSourceThing")]
pub enum Made {
    Page,
    Sheet,
}

impl Made {
    const fn kind(self) -> ThingKind {
        match self {
            Self::Page => ThingKind::Page,
            Self::Sheet => ThingKind::Sheet,
        }
    }
}

fn invalid(field: &'static str, message: impl Into<Cow<'static, str>>) -> OpError {
    OpError::Invalid {
        field: Cow::Borrowed(field),
        message: message.into(),
    }
}

/// A file's format as a page or a sheet reads it, by its name and then by
/// what the source says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reads {
    Page(PageFile),
    Sheet(SheetFile),
}

fn reads(name: &str, mime: Option<&str>) -> Option<Reads> {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    let mime = mime.map(|mime| mime.split(';').next().unwrap_or(mime).trim());
    match extension.as_deref() {
        Some("xlsx") => return Some(Reads::Sheet(SheetFile::Xlsx)),
        Some("csv") => return Some(Reads::Sheet(SheetFile::Csv)),
        _ => {}
    }
    if let Some(page) = pages::readable(Some(name), None) {
        return Some(Reads::Page(page));
    }
    match mime {
        Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet") => {
            Some(Reads::Sheet(SheetFile::Xlsx))
        }
        Some("text/csv") => Some(Reads::Sheet(SheetFile::Csv)),
        _ => pages::readable(None, mime).map(Reads::Page),
    }
}

/// The source's refusal of a whole file's bytes, in this operation's words.
fn fetch_error(error: CallError) -> OpError {
    match error {
        CallError::TooLarge(most) => invalid(
            "ref",
            format!(
                "That file is larger than the {} MB this takes.",
                most / (1024 * 1024)
            ),
        ),
        other => other.into(),
    }
}

// ---------------------------------------------------------------------------
// file_source_import

pub struct FileSourceImport;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileSourceImportInput {
    /// The file source (its module id, from file_store_list).
    pub module_id: IdRef,
    /// The file's ref in the source (from file_source_list).
    #[serde(rename = "ref")]
    pub reference: String,
    /// The space the new page or sheet goes in: its id, link or key, or
    /// "me" for your own space.
    pub to_space_id: IdRef,
    /// What to make of it: `page` or `sheet`. Left out, what the file is: a
    /// Word, Markdown or text file is a page, an Excel or CSV file a sheet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Made>,
    /// The new page's or sheet's title. Left out, the document's own title,
    /// or the file's name. One already taken there is numbered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Targeted for FileSourceImportInput {
    fn target(&self) -> Target {
        Target::Space(self.to_space_id.id())
    }
}

/// What was made of the file, and who can open it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileBroughtIn {
    /// The new page's or sheet's id.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: Made,
    pub title: String,
    /// The space it is in.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// Who can open what is in that space.
    pub audience: Audience,
    /// What the file held that a page can't, left out ("images and
    /// drawings", "footnotes"). Empty for a sheet.
    pub set_aside: Vec<String>,
    /// The file as the source described it when it was read. The page or
    /// sheet is a copy of it then: later changes to either don't reach
    /// the other.
    pub file: FileItem,
}

/// What a read file holds, ready to be written.
enum Read {
    Page(pages::ReadFile),
    Sheet(Vec<crate::sheets::Change>),
}

impl Operation for FileSourceImport {
    const NAME: &'static str = "file_source_import";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    // Making a page or a sheet where it goes is checked there.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // The source is called with no transaction held: the request id is
    // reserved in a short one first, and the page or sheet is written with
    // its answer in another after.
    const OWN_TRANSACTION: bool = true;
    // A rule would bring in whatever a ref names at that moment, with
    // nobody looking: a person or an agent asks for a file.
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Bring in a file from a file source";
    const DESCRIPTION: &'static str = "Make a page or a sheet here from a file in an outside \
        store connected as a file source (file_store_list has the stores, file_source_list \
        their files). A Word (.docx), Markdown or text file becomes a page; an Excel (.xlsx) \
        or CSV file becomes a sheet. It goes in a space (toSpaceId; \"me\" is your own space) \
        and needs a role that makes pages or sheets there. This is a copy of the file as it \
        is now, not a sync: later changes to the file or to the page don't reach the other; \
        bring it in again, or file_source_send a copy back. setAside says what the file held \
        that a page can't. A page takes a file up to 20 MB, a sheet up to 5 MB.";
    const EMITS: &'static [&'static str] = &["doc.tree_changed", "page.updated", "sheet.updated"];

    type Input = FileSourceImportInput;
    type Output = FileBroughtIn;

    async fn run(
        call: &mut OpCall<'_>,
        input: FileSourceImportInput,
    ) -> Result<FileBroughtIn, OpError> {
        let to = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let by = call.account_id();
        let state = call.state;
        let (source, asker) = usable(call, input.module_id.id()).await?;
        // Where a kind is asked for, whether the caller makes it there is
        // known before the source is called at all.
        if let Some(asked) = input.kind {
            let kind = asked.kind();
            may_put_in(call, to, makes(kind), kind.module(), Self::NAME).await?;
        }
        call.let_go().await?;

        let file = source.get(state, asker, &input.reference).await?;
        if file.kind == FileKind::Folder {
            return Err(invalid(
                "ref",
                "That is a folder. Bring in one of the files in it (file_source_list).",
            ));
        }
        let format = reads(&file.name, file.mime.as_deref()).ok_or_else(|| {
            invalid(
                "ref",
                "That file can't be read as a page or a sheet. A page reads Word (.docx), \
                 Markdown and text; a sheet reads Excel (.xlsx) and CSV.",
            )
        })?;
        let made = match format {
            Reads::Page(_) => Made::Page,
            Reads::Sheet(_) => Made::Sheet,
        };
        if input.kind.is_some_and(|asked| asked != made) {
            return Err(invalid(
                "kind",
                match made {
                    Made::Page => "That file reads as a page, not a sheet.",
                    Made::Sheet => "That file reads as a sheet, not a page.",
                },
            ));
        }
        let kind = made.kind();
        may_put_in(call, to, makes(kind), kind.module(), Self::NAME).await?;
        call.let_go().await?;

        let most = match format {
            Reads::Page(_) => pages::MAX_IMPORT_BYTES,
            Reads::Sheet(_) => sheet_files::MAX_IMPORT_BYTES,
        };
        if file
            .size
            .is_some_and(|size| usize::try_from(size).map_or(true, |size| size > most))
        {
            return Err(fetch_error(CallError::TooLarge(most)));
        }
        let bytes = source
            .bytes(state, asker, &input.reference, most)
            .await
            .map_err(fetch_error)?;
        if bytes.is_empty() {
            return Err(invalid("ref", "That file is empty."));
        }
        let read = match format {
            Reads::Page(page) => Read::Page(pages::read_page_file(state, page, bytes)?),
            Reads::Sheet(sheet) => {
                // Reading a workbook is the slow part: off the request's thread.
                let tabs = tokio::task::spawn_blocking(move || {
                    sheet_files::read(
                        &crate::sheets::engine::IronCalc,
                        sheet,
                        &bytes,
                        crate::sheets::FIRST_TAB_NAME,
                    )
                })
                .await
                .map_err(|_| OpError::Unavailable)?
                .map_err(|message| {
                    invalid("ref", format!("That file can't be a sheet. {message}"))
                })?;
                Read::Sheet(sheet_files::changes_for(
                    crate::sheets::FIRST_TAB_NAME,
                    &tabs,
                ))
            }
        };

        // What the caller could do there when this began may have changed
        // while the source answered.
        may_put_in(call, to, makes(kind), kind.module(), Self::NAME).await?;
        let (id, title, set_aside) = match read {
            Read::Page(read) => {
                let title = pages::title_for(input.title, read.title, Some(&file.name));
                let writer = crate::memory::Writer::from(call.ctx);
                let tx = call.tx().await?;
                crate::memory::lock_page_trees(tx, &[to]).await?;
                crate::docs::lock_tree(tx, to).await?;
                let title = crate::memory::free_page_title(tx, to, &title).await?;
                let page = crate::memory::PageInput {
                    title: Some(title.clone()),
                    body: Some(read.body),
                    note: Some("Brought in from a file source".to_owned()),
                    ..crate::memory::PageInput::default()
                };
                let id = crate::memory::create_page(tx, writer, to, &page).await?;
                let set_aside = read.set_aside.iter().map(|&what| what.to_owned()).collect();
                (id, title, set_aside)
            }
            Read::Sheet(changes) => {
                let wanted = input
                    .title
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| {
                        file.name
                            .rsplit_once('.')
                            .map_or(file.name.as_str(), |(stem, _)| stem)
                            .to_owned()
                    });
                let wanted: String = wanted
                    .chars()
                    .map(|character| {
                        if character.is_control() {
                            ' '
                        } else {
                            character
                        }
                    })
                    .take(crate::sheets::MAX_NAME_CHARACTERS)
                    .collect();
                let name = crate::sheets::normalize_name(&wanted)
                    .unwrap_or_else(|| "Imported sheet".to_owned());
                let tx = call.tx().await?;
                crate::docs::lock_tree(tx, to).await?;
                let name = crate::sheets::copying::free_name(tx, to, &name).await?;
                let sheet = match crate::sheets::create(
                    tx,
                    to,
                    by,
                    &name,
                    "",
                    crate::sheets::FIRST_TAB_NAME,
                )
                .await?
                {
                    crate::sheets::CreateOutcome::Created(sheet) => sheet,
                    crate::sheets::CreateOutcome::NameTaken(_) => {
                        return Err(invalid("title", "A sheet there already has that name."));
                    }
                    crate::sheets::CreateOutcome::ProjectFull => {
                        return Err(OpError::Conflict {
                            reason: ConflictReason::State {
                                code: "sheet_limit",
                            },
                            message: "That space holds as many sheets as it takes. Archive one \
                                      first."
                                .into(),
                            current: None,
                        });
                    }
                };
                let applied = crate::sheets::apply_import(tx, &sheet, by, &changes, 0)
                    .await?
                    .map_err(|problem| {
                        invalid(
                            "ref",
                            format!("That file can't be a sheet. {}", problem.message),
                        )
                    })?;
                crate::events::notice::sheet_updated(tx, to, sheet.id, applied.revision).await?;
                (sheet.id, sheet.name, Vec::new())
            }
        };
        joined(call, kind, id, to).await?;
        let tx = call.tx().await?;
        let audience = audience_of(tx, to).await?;
        call.audit_target(
            kind.key(),
            id,
            json!({ "fromFileSource": source.install.module_id }),
        );
        Ok(FileBroughtIn {
            id,
            kind: made,
            title,
            space_id: to,
            audience,
            set_aside,
            file,
        })
    }
}

// ---------------------------------------------------------------------------
// file_source_send

pub struct FileSourceSend;

/// The file a copy is sent as.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[schemars(rename = "FileSourceSendFormat")]
pub enum SendAs {
    Docx,
    Markdown,
    Xlsx,
    Csv,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileSourceSendInput {
    /// The file source (its module id, from file_store_list). It must take
    /// new files (`takesFiles`).
    pub module_id: IdRef,
    /// What to send a copy of: `page` or `sheet`.
    pub kind: Made,
    /// The page or sheet: its id or a link to it.
    pub id: IdRef,
    /// The file to send it as. A page: `docx` (the default) or `markdown`.
    /// A sheet: `xlsx` (the default, every tab) or `csv` (one tab's values).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<SendAs>,
    /// The folder it goes in, by its ref in the source (file_source_list).
    /// Left out, the source's root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The file's name there, without its extension. Left out, the page's
    /// or sheet's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// For `csv`, the tab by its id or name. Left out, the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
}

impl Targeted for FileSourceSendInput {
    fn target(&self) -> Target {
        Target::thing(self.kind.kind().key(), self.id.id())
    }
}

/// The file the source made of the copy.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileSent {
    /// The new file, as the source describes it. It is a copy of the page
    /// or sheet as it read when it was sent: later changes here don't
    /// reach it.
    pub file: FileItem,
    /// The format it was sent as.
    pub format: SendAs,
    /// The copy's size.
    pub bytes: u64,
}

/// The file kinds a copy of `made` goes out as: what was asked for, or the
/// one that keeps the most.
fn send_as(made: Made, asked: Option<SendAs>) -> Result<SendAs, OpError> {
    match (made, asked) {
        (Made::Page, None) => Ok(SendAs::Docx),
        (Made::Sheet, None) => Ok(SendAs::Xlsx),
        (Made::Page, Some(format @ (SendAs::Docx | SendAs::Markdown)))
        | (Made::Sheet, Some(format @ (SendAs::Xlsx | SendAs::Csv))) => Ok(format),
        (Made::Page, Some(_)) => Err(invalid("format", "A page is sent as docx or markdown.")),
        (Made::Sheet, Some(_)) => Err(invalid("format", "A sheet is sent as xlsx or csv.")),
    }
}

impl Operation for FileSourceSend {
    const NAME: &'static str = "file_source_send";
    // Nothing here changes: what it makes is the file in the source.
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    // Reading the page or sheet is what it takes, as a download does.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // The source is called with no transaction held. A call that stopped
    // after the source took the file is not run again by its retry, which
    // is told the outcome isn't known: look in the source.
    const OWN_TRANSACTION: bool = true;
    // The source's `put` is a call it declares, and the caller ran it.
    const EMITS: &'static [&'static str] = &["module.operation_ran"];
    const TITLE: &'static str = "Send a copy to a file source";
    const DESCRIPTION: &'static str = "Put a copy of a page or a sheet into an outside store \
        connected as a file source that takes new files (file_store_list: takesFiles). A page \
        goes as a Word file (docx, the default) or Markdown; a sheet as an Excel file (xlsx, \
        the default, every tab) or one tab's values as CSV. It is written as you read it, into \
        a folder there (its ref from file_source_list; the root when left out), as a new file: \
        nothing there is replaced. This is a copy as it reads now, not a sync: later changes \
        here don't reach the file. Up to 10 MB. Needs only that you can read the page or \
        sheet, as a download does; the store decides whether your account may write there.";

    type Input = FileSourceSendInput;
    type Output = FileSent;

    async fn run(call: &mut OpCall<'_>, input: FileSourceSendInput) -> Result<FileSent, OpError> {
        let state = call.state;
        let account = call.account_id();
        let kind = input.kind.kind();
        let id = input.id.id();
        let format = send_as(input.kind, input.format)?;
        if input.tab.is_some() && format != SendAs::Csv {
            return Err(invalid("tab", "A tab is chosen only for csv."));
        }
        let folder = input
            .folder
            .as_deref()
            .map(str::trim)
            .filter(|folder| !folder.is_empty());
        let (source, asker) = usable(call, input.module_id.id()).await?;
        if !(source.spec.put && source.spec.calls.put.is_some()) {
            return Err(invalid(
                "moduleId",
                "That file source doesn't take new files (file_store_list: takesFiles).",
            ));
        }
        // The page or sheet as the caller reads it, or it isn't found.
        let (space, title) = source_of(call, kind, id).await?;
        let wanted = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&title)
            .to_owned();
        let (bytes, name) = match format {
            SendAs::Docx | SendAs::Markdown => {
                call.let_go().await?;
                let file = if format == SendAs::Docx {
                    PageFile::Docx
                } else {
                    PageFile::Markdown
                };
                let page = crate::memory::get_page(&state.pool, id, account)
                    .await?
                    .ok_or(OpError::not_found("That page"))?;
                let bytes = pages::page_file(state, account, &page, file).await?;
                (bytes, pages::page_file_name(&wanted, file))
            }
            SendAs::Xlsx | SendAs::Csv => {
                let file = if format == SendAs::Xlsx {
                    SheetFile::Xlsx
                } else {
                    SheetFile::Csv
                };
                let tx = call.tx().await?;
                let sheet = crate::sheets::find(&mut **tx, space, &id.to_string())
                    .await?
                    .filter(|sheet| sheet.id == id)
                    .ok_or(OpError::not_found("That sheet"))?;
                let (bytes, _) =
                    crate::sheets::http::sheet_file(tx, &sheet, file, input.tab.as_deref())
                        .await?
                        .ok_or(OpError::not_found("That tab"))?;
                call.let_go().await?;
                (bytes, crate::sheets::http::sheet_file_name(&wanted, file))
            }
        };
        if bytes.len() > MAX_PUT_BYTES {
            return Err(invalid(
                "id",
                format!(
                    "That copy is {} MB, and a file source takes up to {} MB.",
                    bytes.len().div_ceil(1024 * 1024),
                    MAX_PUT_BYTES / (1024 * 1024)
                ),
            ));
        }
        let file = source
            .put(state, asker, folder, &name, &bytes)
            .await
            .map_err(|error| match error {
                // A store that refuses the write says so in its own words.
                CallError::Refused {
                    status: 401 | 403,
                    message,
                } => OpError::Denied {
                    reason: crate::ops::DenyReason::Rule,
                    message: message
                        .unwrap_or_else(|| "The file source refused the new file.".to_owned())
                        .into(),
                },
                other => OpError::from(other),
            })?;
        // Told to the one who sent it, as any call to a connected module
        // is: which module and which call, never what was sent.
        let workspace = call.ctx.workspace_id;
        let tx = call.tx().await?;
        let mut ran = crate::events::NewEvent::thing(
            &crate::events::catalog::MODULE_OPERATION_RAN,
            workspace,
            "",
            Uuid::nil(),
        )
        .audience(crate::events::Audience::Account(account))
        .workspace(workspace)
        .actor(account)
        .payload(json!({ "moduleId": source.install.module_id, "operation": "fileSource.put" }));
        ran.thing = None;
        ran.space_id = None;
        crate::events::emit(tx, ran).await?;
        call.audit_target(
            kind.key(),
            id,
            json!({ "sentToFileSource": source.install.module_id, "bytes": bytes.len() }),
        );
        Ok(FileSent {
            file,
            format,
            bytes: bytes.len() as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_by_its_name_then_by_what_the_source_says_it_is() {
        assert_eq!(reads("plan.docx", None), Some(Reads::Page(PageFile::Docx)));
        assert_eq!(
            reads("Notes.MD", None),
            Some(Reads::Page(PageFile::Markdown))
        );
        assert_eq!(
            reads("notes.txt", None),
            Some(Reads::Page(PageFile::Markdown))
        );
        assert_eq!(
            reads("budget.xlsx", None),
            Some(Reads::Sheet(SheetFile::Xlsx))
        );
        assert_eq!(
            reads("rows.csv", Some("text/plain")),
            Some(Reads::Sheet(SheetFile::Csv))
        );
        // A store's own document has no extension: the source says what
        // its content call answers.
        assert_eq!(
            reads(
                "Plan for Q3",
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
            ),
            Some(Reads::Page(PageFile::Docx))
        );
        assert_eq!(
            reads(
                "Budget",
                Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
            ),
            Some(Reads::Sheet(SheetFile::Xlsx))
        );
        assert_eq!(
            reads("Budget v1.2", Some("text/csv; charset=utf-8")),
            Some(Reads::Sheet(SheetFile::Csv))
        );
        assert_eq!(reads("photo.png", Some("image/png")), None);
        assert_eq!(reads("slides.pdf", Some("application/pdf")), None);
        assert_eq!(reads("no extension", None), None);
    }

    #[test]
    fn a_copy_goes_out_as_a_file_its_kind_writes() {
        assert_eq!(send_as(Made::Page, None).ok(), Some(SendAs::Docx));
        assert_eq!(send_as(Made::Sheet, None).ok(), Some(SendAs::Xlsx));
        assert_eq!(
            send_as(Made::Page, Some(SendAs::Markdown)).ok(),
            Some(SendAs::Markdown)
        );
        assert_eq!(
            send_as(Made::Sheet, Some(SendAs::Csv)).ok(),
            Some(SendAs::Csv)
        );
        assert!(send_as(Made::Page, Some(SendAs::Xlsx)).is_err());
        assert!(send_as(Made::Sheet, Some(SendAs::Docx)).is_err());
    }
}
