//! Every modal is a small type that owns its own state + keyboard behaviour and
//! returns an outcome enum from `handle()`; `App` owns all rendering and applies
//! the outcome.

pub mod command_dialog;
pub mod copy_dialog;
pub mod copy_job;
pub mod delete_dialog;
pub mod editor_dialog;
pub mod help_dialogs;
pub mod info_dialog;
pub mod list_picker;
pub mod make_file_dialog;
pub mod mkdir_dialog;
pub mod text_field;
pub mod viewer_search_dialog;
