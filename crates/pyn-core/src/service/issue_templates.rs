//! Reading issue templates from the default branch (docs/concepts/issue-templates.md).

use pyn_object::FileMode;

use super::RepoService;
use crate::error::{PynError, Result};
use crate::issue_template::{
    FileRead, TEMPLATE_DIRS, TEMPLATE_FILE_MAX, TEMPLATE_FILES_MAX, TemplateProblem, TemplateSet,
    assemble, is_template_file,
};
use crate::types::RepoPath;

impl RepoService {
    pub async fn issue_templates(&self) -> Result<TemplateSet> {
        self.read_templates(None).await
    }

    /// The set, or with `only` just the file of that name. Symlinks and subfolders are passed over.
    pub(super) async fn read_templates(&self, only: Option<&str>) -> Result<TemplateSet> {
        let at = self.read_at(None, None).await?;
        let empty = TemplateSet {
            blank_issues: true,
            ..TemplateSet::default()
        };
        let Some(tip) = at.commit else {
            return Ok(empty);
        };
        for dir in TEMPLATE_DIRS {
            let folder = RepoPath::new(dir)?;
            let Some(entries) = self.folder_entries(&tip, Some(&folder)).await? else {
                continue;
            };
            let mut files: Vec<_> = entries
                .into_iter()
                .filter(|e| matches!(e.mode, FileMode::Regular | FileMode::Executable))
                .filter_map(|e| Some((String::from_utf8(e.name).ok()?, e.id)))
                .filter(|(name, _)| is_template_file(name))
                .collect();
            if files.is_empty() {
                continue;
            }
            files.sort_by(|a, b| a.0.cmp(&b.0));
            let left_out = files.len().saturating_sub(TEMPLATE_FILES_MAX);
            files.truncate(TEMPLATE_FILES_MAX);
            files.retain(|(name, _)| only.is_none_or(|o| o == name));
            let mut reads = Vec::with_capacity(files.len());
            for (name, id) in files {
                let read: FileRead = match self.objects.get_limited(&id, TEMPLATE_FILE_MAX).await {
                    Ok(Some(bytes)) => Ok(bytes),
                    Ok(None) => return Err(PynError::ObjectMissing(id.to_string())),
                    Err(PynError::ObjectTooLarge { .. }) => Err("larger than 64 KiB".into()),
                    Err(e) => return Err(e),
                };
                reads.push((name, read));
            }
            let mut set = assemble(dir, reads);
            if left_out > 0 {
                set.problems.push(TemplateProblem {
                    path: dir.to_string(),
                    message: format!(
                        "only the first {TEMPLATE_FILES_MAX} files are read; {left_out} left out"
                    ),
                    skipped: true,
                });
            }
            return Ok(set);
        }
        Ok(empty)
    }
}
