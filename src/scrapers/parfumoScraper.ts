import * as cheerio from 'cheerio';
import logger from '../utils/logger';
import config from '../config/config';
import { Perfume } from '../types';
import { HtmlExtractor } from './HtmlExtractor';
import { UrlProcessor } from './UrlProcessor';
import { detectErrorPage } from './errorDetection';

const MAX_SIMILAR_FRAGRANCES = 10;

class ParfumoScraper {
  private htmlExtractor = new HtmlExtractor();
  private urlProcessor = new UrlProcessor();

  private get baseUrl(): string {
    return config.scraper.baseUrl;
  }

  /** Parse a perfume's detail page. */
  parseDetailsHtml(html: string, fullUrl: string): Perfume {
      const $ = cheerio.load(html);

      detectErrorPage($, fullUrl);

      const parsed = this.urlProcessor.parsePerfumeUrl(fullUrl);
      const urlBrand = parsed?.brand ?? '';
      const urlName = parsed?.name ?? '';
      const year = parsed?.year;

      const htmlName = this.htmlExtractor.extractName($);
      const htmlBrand = this.htmlExtractor.extractBrand($);
      const name = htmlName || urlName;
      const brand = htmlBrand || urlBrand;
      logger.debug(`Name source: ${htmlName ? 'HTML' : 'URL'}, Brand source: ${htmlBrand ? 'HTML' : 'URL'}`);

      // Extract other information
      const concentration = this.htmlExtractor.extractText($, '.concentration, .perfume-concentration, .type');
      const gender = this.htmlExtractor.extractGender($);
      logger.debug(`Extracted gender for ${brand} - ${name}: ${gender || 'undefined'}`);
      const description = this.htmlExtractor.extractText($, '.description, .perfume-description, .main-description, p.desc');

      // Extract notes
      const notes = this.htmlExtractor.extractNotes($);

      // Extract accords
      const accords = this.htmlExtractor.extractAccords($);

      // Extract all rating dimensions
      const ratings = this.htmlExtractor.extractAllRatings($);

      // Debug: Save HTML if rating extraction failed (only when DEBUG_HTML is enabled)
      const hasRatingFailures = !ratings.longevity || !ratings.sillage || !ratings.bottle || !ratings.priceValue;
      if (hasRatingFailures) {
        logger.warn(`⚠️  Rating extraction failed`);
        logger.warn(`Missing ratings: ${!ratings.longevity ? 'longevity ' : ''}${!ratings.sillage ? 'sillage ' : ''}${!ratings.bottle ? 'bottle ' : ''}${!ratings.priceValue ? 'priceValue' : ''}`);
      }

      // Extract image
      const imageUrl = this.htmlExtractor.extractMainImage($, this.baseUrl);

      // Extract similar fragrances
      const similarFragrances = this.htmlExtractor.extractSimilarFragrances($, MAX_SIMILAR_FRAGRANCES);

      // Extract community stats
      const communityStats = this.htmlExtractor.extractCommunityStats($);

      // Extract ranking
      const ranking = this.htmlExtractor.extractRanking($);

      // Extract perfumer
      const perfumer = this.htmlExtractor.extractPerfumer($);

      // Extract production status
      const productionStatus = this.htmlExtractor.extractProductionStatus($);

      return {
        name,
        brand,
        year,
        url: fullUrl,
        imageUrl,
        concentration,
        gender,
        description,
        notes,
        accords,
        rating: ratings.scent,
        totalRatings: ratings.totalRatings,
        longevity: ratings.longevity,
        longevityRatingCount: ratings.longevityRatingCount,
        sillage: ratings.sillage,
        sillageRatingCount: ratings.sillageRatingCount,
        bottleRating: ratings.bottle,
        bottleRatingCount: ratings.bottleRatingCount,
        priceValue: ratings.priceValue,
        priceValueRatingCount: ratings.priceValueRatingCount,
        reviewCount: communityStats.reviewCount,
        statementCount: communityStats.statementCount,
        photoCount: communityStats.photoCount,
        rank: ranking.rank,
        rankCategory: ranking.rankCategory,
        perfumer,
        productionStatus,
        similarFragrances,
        scrapedAt: new Date(),
      };

  }
}

export default new ParfumoScraper();
