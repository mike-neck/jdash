use anyhow::{anyhow, Result};
use crate::maven::coordinate::MavenCoordinate;
use std::collections::HashSet;
use std::path::PathBuf;
use tokio::fs;
use tokio::io::AsyncWriteExt;

pub struct Resolver {
    client: reqwest::Client,
    local_repo: PathBuf,
}

impl Resolver {
    pub fn new(local_repo: PathBuf) -> Self {
        Self {
            client: reqwest::Client::new(),
            local_repo,
        }
    }

    pub async fn resolve(&self, coord: &MavenCoordinate) -> Result<Vec<PathBuf>> {
        let mut downloaded_files = Vec::new();
        let mut resolved_coords = HashSet::new();
        self.resolve_recursive(coord, &mut downloaded_files, &mut resolved_coords)
            .await?;
        Ok(downloaded_files)
    }

    #[async_recursion::async_recursion]
    async fn resolve_recursive(
        &self,
        coord: &MavenCoordinate,
        downloaded_files: &mut Vec<PathBuf>,
        resolved_coords: &mut HashSet<String>,
    ) -> Result<()> {
        let coord_key = format!("{}:{}", coord.group_id, coord.artifact_id);
        if resolved_coords.contains(&coord_key) {
            return Ok(());
        }
        resolved_coords.insert(coord_key);

        // JARのダウンロード
        let jar_path = self.download_artifact(coord, "jar").await?;
        if !downloaded_files.contains(&jar_path) {
            downloaded_files.push(jar_path);
        }

        // POMのダウンロードと解析
        let pom_path = self.download_artifact(coord, "pom").await?;
        let pom_content = fs::read_to_string(pom_path).await?;
        let doc = roxmltree::Document::parse(&pom_content)?;

        let mut deps_to_resolve = Vec::new();

        if let Some(dependencies_node) = doc.descendants().find(|n| n.has_tag_name("dependencies")) {
            for dep in dependencies_node
                .children()
                .filter(|c| c.has_tag_name("dependency"))
            {
                let group_id = dep
                    .children()
                    .find(|c| c.has_tag_name("groupId"))
                    .and_then(|c| c.text())
                    .unwrap_or("");
                let artifact_id = dep
                    .children()
                    .find(|c| c.has_tag_name("artifactId"))
                    .and_then(|c| c.text())
                    .unwrap_or("");
                let version = dep
                    .children()
                    .find(|c| c.has_tag_name("version"))
                    .and_then(|c| c.text())
                    .unwrap_or("");
                let scope = dep
                    .children()
                    .find(|c| c.has_tag_name("scope"))
                    .and_then(|c| c.text())
                    .unwrap_or("compile");

                if !group_id.is_empty()
                    && !artifact_id.is_empty()
                    && !version.is_empty()
                    && (scope == "compile" || scope == "runtime")
                {
                    // プロパティ置換の簡易対応（例: ${project.version}）
                    let version = if version == "${project.version}" {
                        &coord.version
                    } else {
                        version
                    };

                    // 再帰的な解決。ただし、$を含む場合はスキップ（簡易化のため）
                    if !version.contains('$') {
                        deps_to_resolve.push(MavenCoordinate {
                            group_id: group_id.to_string(),
                            artifact_id: artifact_id.to_string(),
                            version: version.to_string(),
                        });
                    }
                }
            }
        }

        for dep_coord in deps_to_resolve {
            self.resolve_recursive(&dep_coord, downloaded_files, resolved_coords)
                .await?;
        }

        Ok(())
    }

    async fn download_artifact(&self, coord: &MavenCoordinate, extension: &str) -> Result<PathBuf> {
        let rel_path = self.get_relative_path(coord, extension);
        let full_path = self.local_repo.join(&rel_path);

        if full_path.exists() {
            return Ok(full_path);
        }

        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).await?;
        }

        let url = format!(
            "https://repo1.maven.org/maven2/{}",
            rel_path.replace("\\", "/")
        );
        println!("Downloading {}...", url);

        let response = self.client.get(&url).send().await?;
        if !response.status().is_success() {
            return Err(anyhow!("Failed to download {}: {}", url, response.status()));
        }

        let content = response.bytes().await?;
        let mut file = fs::File::create(&full_path).await?;
        file.write_all(&content).await?;

        Ok(full_path)
    }

    fn get_relative_path(&self, coord: &MavenCoordinate, extension: &str) -> String {
        let group_path = coord.group_id.replace('.', "/");
        format!(
            "{}/{}/{}/{}-{}.{}",
            group_path, coord.artifact_id, coord.version, coord.artifact_id, coord.version, extension
        )
    }
}
