import Database from 'better-sqlite3';
import path from 'path';
import fs from 'fs/promises';
import config from '../config/config';
import logger from '../utils/logger';
import { Perfume } from '../types';
import { DatabaseError } from '../api/middleware/errorHandler';
import { validateGender } from '../utils/validation';

interface DatabaseRow {
  [key: string]: any;
}

interface PerfumeRow extends DatabaseRow {
  id: number;
  brand: string;
  name: string;
  year: number | null;
  url: string;
  image_url: string | null;
  concentration: string | null;
  gender: string | null;
  description: string | null;
  notes_top: string;
  notes_heart: string;
  notes_base: string;
  accords: string;
  rating: number | null;
  total_ratings: number | null;
  longevity: number | null;
  longevity_rating_count: number | null;
  sillage: number | null;
  sillage_rating_count: number | null;
  bottle: number | null;
  bottle_rating_count: number | null;
  price_value: number | null;
  price_value_rating_count: number | null;
  review_count: number | null;
  statement_count: number | null;
  photo_count: number | null;
  rank: number | null;
  rank_category: string | null;
  perfumer: string | null;
  similar_fragrances: string;
  scraped_at: string;
}

class DatabaseService {
  private db: Database.Database | null = null;

  async initialize(): Promise<void> {
    try {
      // Ensure data directory exists
      const dbDir = path.dirname(config.database.path);
      await fs.mkdir(dbDir, { recursive: true });

      // Open database
      this.db = new Database(config.database.path);

      // Create tables
      this.createTables();

      logger.info('Database initialized successfully');
    } catch (error) {
      logger.error('Failed to initialize database:', error);
      throw error;
    }
  }

  private createTables(): void {
    if (!this.db) throw new DatabaseError('Database not initialized');

    this.db.pragma('foreign_keys = ON');

    // Perfumes table
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS perfumes (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        brand TEXT NOT NULL,
        name TEXT NOT NULL,
        year INTEGER,
        url TEXT UNIQUE NOT NULL,
        image_url TEXT,
        concentration TEXT,
        gender TEXT,
        description TEXT,
        notes_top TEXT,
        notes_heart TEXT,
        notes_base TEXT,
        accords TEXT,
        rating REAL,
        total_ratings INTEGER,
        longevity REAL,
        longevity_rating_count INTEGER,
        sillage REAL,
        sillage_rating_count INTEGER,
        bottle REAL,
        bottle_rating_count INTEGER,
        price_value REAL,
        price_value_rating_count INTEGER,
        review_count INTEGER,
        statement_count INTEGER,
        photo_count INTEGER,
        rank INTEGER,
        rank_category TEXT,
        perfumer TEXT,
        similar_fragrances TEXT,
        scraped_at DATETIME NOT NULL,
        UNIQUE(brand, name, year)
      )
    `);

    // Migrations: Add new columns to existing tables
    const migrations = [
      { column: 'bottle', type: 'REAL', desc: 'bottle rating' },
      { column: 'longevity_rating_count', type: 'INTEGER', desc: 'longevity vote count' },
      { column: 'sillage_rating_count', type: 'INTEGER', desc: 'sillage vote count' },
      { column: 'bottle_rating_count', type: 'INTEGER', desc: 'bottle vote count' },
      { column: 'price_value_rating_count', type: 'INTEGER', desc: 'price-value vote count' },
      { column: 'review_count', type: 'INTEGER', desc: 'review count' },
      { column: 'statement_count', type: 'INTEGER', desc: 'statement count' },
      { column: 'photo_count', type: 'INTEGER', desc: 'photo count' },
      { column: 'rank', type: 'INTEGER', desc: 'ranking position' },
      { column: 'rank_category', type: 'TEXT', desc: 'ranking category' },
      { column: 'perfumer', type: 'TEXT', desc: 'perfumer name' },
      { column: 'production_status', type: 'TEXT', desc: 'production status' },
    ];

    for (const migration of migrations) {
      try {
        this.db.exec(`ALTER TABLE perfumes ADD COLUMN ${migration.column} ${migration.type}`);
        logger.info(`Added ${migration.column} column to perfumes table`);
      } catch (error: any) {
        // Column may already exist, ignore error
        if (!error.message.includes('duplicate column name')) {
          logger.debug(`Migration for ${migration.column} failed (may already exist)`);
        }
      }
    }

    // Clean up legacy tables
    this.db.exec('DROP TABLE IF EXISTS request_logs');
    this.db.exec('DROP TABLE IF EXISTS subusers');

    // Migration: drop the cached_until column (the age of a row is its scraped_at)
    try {
      const cols = this.db.pragma('table_info(perfumes)') as Array<{ name: string }>;
      if (cols.some(c => c.name === 'cached_until')) {
        this.db.exec('ALTER TABLE perfumes DROP COLUMN cached_until');
        logger.info('Dropped cached_until column from perfumes table');
      }
    } catch (error: any) {
      logger.debug('Migration for perfumes.cached_until removal failed:', error.message);
    }

    // Create indexes
    this.db.exec('CREATE INDEX IF NOT EXISTS idx_perfumes_brand ON perfumes(brand)');
  }

  // Perfume methods

  savePerfume(perfume: Perfume): void {
    if (!this.db) throw new DatabaseError('Database not initialized');

    const stmt = this.db.prepare(`
      INSERT OR REPLACE INTO perfumes (
        brand, name, year, url, image_url, concentration, gender,
        description, notes_top, notes_heart, notes_base, accords,
        rating, total_ratings, longevity, longevity_rating_count,
        sillage, sillage_rating_count, bottle, bottle_rating_count,
        price_value, price_value_rating_count, review_count, statement_count,
        photo_count, rank, rank_category, perfumer, production_status,
        similar_fragrances, scraped_at
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);

    stmt.run(
      perfume.brand,
      perfume.name,
      perfume.year || null,
      perfume.url,
      perfume.imageUrl || null,
      perfume.concentration || null,
      perfume.gender || null,
      perfume.description || null,
      JSON.stringify(perfume.notes?.top || []),
      JSON.stringify(perfume.notes?.heart || []),
      JSON.stringify(perfume.notes?.base || []),
      JSON.stringify(perfume.accords || []),
      perfume.rating || null,
      perfume.totalRatings || null,
      perfume.longevity || null,
      perfume.longevityRatingCount || null,
      perfume.sillage || null,
      perfume.sillageRatingCount || null,
      perfume.bottleRating || null,
      perfume.bottleRatingCount || null,
      perfume.priceValue || null,
      perfume.priceValueRatingCount || null,
      perfume.reviewCount || null,
      perfume.statementCount || null,
      perfume.photoCount || null,
      perfume.rank || null,
      perfume.rankCategory || null,
      perfume.perfumer || null,
      perfume.productionStatus || null,
      JSON.stringify(perfume.similarFragrances || []),
      perfume.scrapedAt.toISOString()
    );
  }

  /** Cached perfume by URL regardless of age, with its age in seconds (for stale-while-revalidate). */
  getPerfumeByUrlAnyAge(url: string): { perfume: Perfume; ageSeconds: number } | null {
    if (!this.db) throw new DatabaseError('Database not initialized');
    const row = this.db.prepare(`
      SELECT *, (julianday('now') - julianday(scraped_at)) * 86400 AS age_seconds FROM perfumes WHERE url = ?
    `).get(url) as (PerfumeRow & { age_seconds: number }) | undefined;
    if (!row) return null;
    return { perfume: this.rowToPerfume(row), ageSeconds: row.age_seconds };
  }

  getDb(): Database.Database {
    if (!this.db) throw new DatabaseError('Database not initialized');
    return this.db;
  }

  private rowToPerfume(row: PerfumeRow): Perfume {
    return {
      id: row.id.toString(),
      brand: row.brand,
      name: row.name,
      year: row.year || undefined,
      url: row.url,
      imageUrl: row.image_url || undefined,
      concentration: row.concentration || undefined,
      gender: validateGender(row.gender),
      description: row.description || undefined,
      notes: {
        top: JSON.parse(row.notes_top || '[]'),
        heart: JSON.parse(row.notes_heart || '[]'),
        base: JSON.parse(row.notes_base || '[]'),
      },
      accords: JSON.parse(row.accords || '[]'),
      rating: row.rating || undefined,
      totalRatings: row.total_ratings || undefined,
      longevity: row.longevity || undefined,
      longevityRatingCount: row.longevity_rating_count || undefined,
      sillage: row.sillage || undefined,
      sillageRatingCount: row.sillage_rating_count || undefined,
      bottleRating: row.bottle || undefined,
      bottleRatingCount: row.bottle_rating_count || undefined,
      priceValue: row.price_value || undefined,
      priceValueRatingCount: row.price_value_rating_count || undefined,
      reviewCount: row.review_count || undefined,
      statementCount: row.statement_count || undefined,
      photoCount: row.photo_count || undefined,
      rank: row.rank || undefined,
      rankCategory: row.rank_category || undefined,
      perfumer: row.perfumer || undefined,
      productionStatus: (['in-production', 'discontinued', 'unknown'].includes(row.production_status) ? row.production_status : undefined) as 'in-production' | 'discontinued' | 'unknown' | undefined,
      similarFragrances: (() => {
        const raw = JSON.parse(row.similar_fragrances || '[]');
        if (raw.length === 0) return [];
        if (typeof raw[0] === 'string') return raw.map((name: string) => ({ name, similarity: 0 }));
        return raw;
      })(),
      scrapedAt: new Date(row.scraped_at),
    };
  }

  healthCheck(): boolean {
    if (!this.db) return false;
    try {
      this.db.prepare('SELECT 1').get();
      return true;
    } catch {
      return false;
    }
  }

  close(): void {
    if (this.db) {
      this.db.close();
      this.db = null;
    }
  }
}

export default new DatabaseService();