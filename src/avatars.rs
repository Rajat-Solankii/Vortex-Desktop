// SPDX-License-Identifier: GPL-3.0-only
//! Profile avatars, as the Vortex app's gallery: anime characters from AniList and movie and
//! TV stars from TMDB, both searchable.

use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Anime,
    Movies,
}

#[derive(Clone, Debug)]
pub struct GalleryAvatar {
    pub name: String,
    /// The show or film they're known for.
    pub subtitle: Option<String>,
    pub image: String,
    pub category: Category,
}

/// Loaded searches, by query.
pub struct Gallery {
    loads: HashMap<String, Load<Vec<GalleryAvatar>>>,
    sender: mpsc::Sender<(String, Vec<GalleryAvatar>)>,
    receiver: mpsc::Receiver<(String, Vec<GalleryAvatar>)>,
}

impl Default for Gallery {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            loads: HashMap::new(),
            sender,
            receiver,
        }
    }
}

const PAGE: usize = 36;

impl Gallery {
    /// The avatars for `query` once loaded; starts loading them otherwise.
    pub fn get(&mut self, query: &str, ctx: &Context) -> Option<&[GalleryAvatar]> {
        while let Ok((key, avatars)) = self.receiver.try_recv() {
            self.loads.insert(key, Load::Ready(avatars));
        }
        let key = query.trim().to_lowercase();
        if !self.loads.contains_key(&key) {
            self.loads.insert(key.clone(), Load::Loading(0));
            let (sender, ctx, search) = (self.sender.clone(), ctx.clone(), key.clone());
            thread::spawn(move || {
                let (anime, people) = std::thread::scope(|scope| {
                    let anime = scope.spawn(|| anime_characters(&search).unwrap_or_default());
                    let people = scope.spawn(|| movie_stars(&search).unwrap_or_default());
                    (
                        anime.join().unwrap_or_default(),
                        people.join().unwrap_or_default(),
                    )
                });
                let _ = sender.send((search, anime.into_iter().chain(people).collect()));
                ctx.request_repaint();
            });
        }
        match self.loads.get(&key) {
            Some(Load::Ready(avatars)) => Some(avatars),
            _ => None,
        }
    }
}

/// AniList's most loved characters, or those matching `search`.
fn anime_characters(search: &str) -> Result<Vec<GalleryAvatar>, String> {
    const QUERY: &str = "query ($search: String, $perPage: Int) { Page(page: 1, perPage: $perPage) { \
        characters(search: $search, sort: [FAVOURITES_DESC]) { id name { full } image { large } \
        media(perPage: 1, sort: [POPULARITY_DESC]) { nodes { title { english romaji } } } } } }";
    let mut variables = serde_json::json!({ "perPage": PAGE });
    if !search.is_empty() {
        variables["search"] = serde_json::Value::from(search);
    }
    let root: serde_json::Value = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("VortexDesktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| error.to_string())?
        .post("https://graphql.anilist.co")
        .json(&serde_json::json!({ "query": QUERY, "variables": variables }))
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(|error| error.to_string())?;
    Ok(root["data"]["Page"]["characters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|character| {
            let image = character["image"]["large"]
                .as_str()
                .filter(|url| !url.contains("/default."))?;
            let name = character["name"]["full"].as_str()?;
            let title = &character["media"]["nodes"][0]["title"];
            let subtitle = title["english"]
                .as_str()
                .or_else(|| title["romaji"].as_str())
                .map(str::to_owned);
            Some(GalleryAvatar {
                name: name.to_owned(),
                subtitle,
                image: image.to_owned(),
                category: Category::Anime,
            })
        })
        .collect())
}

/// TMDB's popular people, or those matching `search`.
fn movie_stars(search: &str) -> Result<Vec<GalleryAvatar>, String> {
    Ok(catalog::fetch_people(search)?
        .into_iter()
        .filter_map(|person| {
            Some(GalleryAvatar {
                image: person.portrait()?,
                subtitle: person
                    .known_for
                    .first()
                    .map(|title| title.name().to_owned()),
                name: person.name,
                category: Category::Movies,
            })
        })
        .take(PAGE)
        .collect())
}
