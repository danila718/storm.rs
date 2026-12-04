use gpui_kit::{AssetSource, SharedString, assets};
use std::borrow::Cow;

assets::icon_assets!(
    WorkspaceIcons,
    [
        FileCode,
        Braces,
        CodeXml,
        Cog,
        Image,
        FileArchive,
        LockKeyhole,
        GitBranch,
        FolderTree,
        SquareTerminal,
        Container,
        Database,
        Package,
        X,
        ArrowLeft,
        ArrowRight,
        GitPullRequest,
        Minus,
        Contrast
    ]
);

/// Keep the component bundle and embed only the extra workspace icons we use.
pub struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = WorkspaceIcons.load(path)? {
            return Ok(Some(bytes));
        }
        assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut paths = assets::Assets.list(path)?;
        paths.extend(WorkspaceIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
