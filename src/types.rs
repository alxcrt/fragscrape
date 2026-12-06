//! The shapes shared across the service.

use serde::{Deserialize, Serialize};

/// Whom a perfume is made for, as the sources say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Gender {
    Male,
    Female,
    Unisex,
}

impl Gender {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Male => "male",
            Self::Female => "female",
            Self::Unisex => "unisex",
        }
    }

    /// The gender, when the text is one of the three the API knows.
    pub fn named(text: &str) -> Option<Self> {
        match text {
            "male" => Some(Self::Male),
            "female" => Some(Self::Female),
            "unisex" => Some(Self::Unisex),
            _ => None,
        }
    }
}

/// Whether a perfume is still made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProductionStatus {
    #[serde(rename = "in-production")]
    InProduction,
    #[serde(rename = "discontinued")]
    Discontinued,
    #[serde(rename = "unknown")]
    Unknown,
}

impl ProductionStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProduction => "in-production",
            Self::Discontinued => "discontinued",
            Self::Unknown => "unknown",
        }
    }

    pub fn named(text: &str) -> Option<Self> {
        match text {
            "in-production" => Some(Self::InProduction),
            "discontinued" => Some(Self::Discontinued),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// The three levels of a perfume's notes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotePyramid {
    pub top: Vec<String>,
    pub heart: Vec<String>,
    pub base: Vec<String>,
}

/// A perfume the first source's page calls similar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimilarFragrance {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub similarity: f64,
}

/// A perfume as its page at the first source describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Perfume {
    pub id: Option<String>,
    pub brand: String,
    pub name: String,
    pub year: Option<i64>,
    pub url: String,
    pub image_url: Option<String>,
    pub concentration: Option<String>,
    pub gender: Option<Gender>,
    pub description: Option<String>,
    pub notes: Option<NotePyramid>,
    pub accords: Option<Vec<String>>,
    /// Overall scent rating (the main rating on the page)
    pub rating: Option<f64>,
    /// Total number of ratings for scent
    pub total_ratings: Option<i64>,
    pub longevity: Option<f64>,
    pub longevity_rating_count: Option<i64>,
    pub sillage: Option<f64>,
    pub sillage_rating_count: Option<i64>,
    pub bottle_rating: Option<f64>,
    pub bottle_rating_count: Option<i64>,
    pub price_value: Option<f64>,
    pub price_value_rating_count: Option<i64>,
    /// Number of in-depth reviews
    pub review_count: Option<i64>,
    /// Number of user statements
    pub statement_count: Option<i64>,
    /// Number of community photos
    pub photo_count: Option<i64>,
    /// Ranking position (e.g. 26)
    pub rank: Option<i64>,
    /// Category ranked in (e.g. "Men's Perfume")
    pub rank_category: Option<String>,
    /// Perfumer name(s)
    pub perfumer: Option<String>,
    pub production_status: Option<ProductionStatus>,
    pub similar_fragrances: Option<Vec<SimilarFragrance>>,
    /// When the page was read, in milliseconds since 1970
    pub scraped_at: i64,
}
