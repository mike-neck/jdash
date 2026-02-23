use anyhow::{anyhow, Result};
use crate::maven::coordinate::MavenCoordinate;
use std::collections::{HashMap, HashSet};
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

        println!("Resolving {}", coord);

        // JARのダウンロード
        let jar_path = self.download_artifact(coord, "jar").await?;
        if !downloaded_files.contains(&jar_path) {
            downloaded_files.push(jar_path);
        }

        // POMのダウンロード
        let pom_path = self.download_artifact(coord, "pom").await?;
        let pom_content = fs::read_to_string(pom_path).await?;
        let doc = roxmltree::Document::parse(&pom_content)?;

        // プロパティの収集 (Parent POM も含む)
        let mut properties = HashMap::new();
        self.collect_properties(&doc, coord, &mut properties).await?;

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
                let version_raw = dep
                    .children()
                    .find(|c| c.has_tag_name("version"))
                    .and_then(|c| c.text())
                    .unwrap_or("");
                let scope = dep
                    .children()
                    .find(|c| c.has_tag_name("scope"))
                    .and_then(|c| c.text())
                    .unwrap_or("compile");

                if !group_id.is_empty() && !artifact_id.is_empty() && (scope == "compile" || scope == "runtime") {
                    let version = self.resolve_property(version_raw, &properties);

                    if !version.is_empty() && !version.contains('$') {
                        deps_to_resolve.push(MavenCoordinate {
                            group_id: group_id.to_string(),
                            artifact_id: artifact_id.to_string(),
                            version,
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

    fn resolve_property(&self, text: &str, properties: &HashMap<String, String>) -> String {
        if !text.contains("${") {
            return text.to_string();
        }

        let mut result = text.to_string();
        // 置換を繰り返してネストされたプロパティも解決する（簡易的な再帰置換）
        for _ in 0..5 {
            let mut changed = false;
            for (key, value) in properties {
                let placeholder = format!("${{{}}}", key);
                if result.contains(&placeholder) {
                    result = result.replace(&placeholder, value);
                    changed = true;
                }
            }
            if !changed || !result.contains("${") {
                break;
            }
        }
        result
    }

    #[async_recursion::async_recursion]
    async fn collect_properties(
        &self,
        doc: &roxmltree::Document<'_>,
        coord: &MavenCoordinate,
        properties: &mut HashMap<String, String>,
    ) -> Result<()> {
        // Parent POM からプロパティを収集
        if let Some(parent_node) = doc.descendants().find(|n| n.has_tag_name("parent")) {
            let group_id = parent_node
                .children()
                .find(|c| c.has_tag_name("groupId"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim();
            let artifact_id = parent_node
                .children()
                .find(|c| c.has_tag_name("artifactId"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim();
            let version = parent_node
                .children()
                .find(|c| c.has_tag_name("version"))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim();

            if !group_id.is_empty() && !artifact_id.is_empty() && !version.is_empty() {
                let parent_coord = MavenCoordinate {
                    group_id: group_id.to_string(),
                    artifact_id: artifact_id.to_string(),
                    version: version.to_string(),
                };

                let parent_pom_path = self.download_artifact(&parent_coord, "pom").await?;
                let parent_pom_content = fs::read_to_string(parent_pom_path).await?;
                let parent_doc = roxmltree::Document::parse(&parent_pom_content)?;

                self.collect_properties(&parent_doc, &parent_coord, properties)
                    .await?;
            }
        }

        // 自 POM のプロパティを追加 (Parent を上書き)
        properties.insert("project.version".to_string(), coord.version.clone());
        properties.insert("project.groupId".to_string(), coord.group_id.clone());
        properties.insert("project.artifactId".to_string(), coord.artifact_id.clone());

        if let Some(props_node) = doc.descendants().find(|n| n.has_tag_name("properties")) {
            for prop in props_node.children().filter(|n| n.is_element()) {
                let key = prop.tag_name().name().to_string();
                let value = prop.text().unwrap_or("").trim().to_string();
                properties.insert(key, value);
            }
        }

        Ok(())
    }
}
