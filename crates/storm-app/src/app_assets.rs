use gpui_kit::{AssetSource, SharedString, assets};
use std::borrow::Cow;

assets::icon_assets!(
    FileIcons,
    [
        FileCode,
        Braces,
        CodeXml,
        Cog,
        Image,
        FileArchive,
        LockKeyhole,
        GitBranch,
        Container,
        Database,
        Package
    ]
);

/// Keep the component bundle and embed only the extra file-tree icons we use.
pub struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = FileIcons.load(path)? {
            return Ok(Some(bytes));
        }
        assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut paths = assets::Assets.list(path)?;
        paths.extend(FileIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
