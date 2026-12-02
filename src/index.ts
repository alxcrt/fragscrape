import type { Server } from 'http';
import express from 'express';
import helmet from 'helmet';
import rateLimit from 'express-rate-limit';
import config from './config/config';
import logger from './utils/logger';
import database from './database/database';
import { errorHandler, notFoundHandler } from './api/middleware/errorHandler';
import { sendError } from './utils/apiResponse';
import { apiKeyAuth } from './api/middleware/apiKeyAuth';
import swaggerUi from 'swagger-ui-express';
import simpleRoutes, { imagesRouter } from './api/routes/simple';
import { initCatalog, imageQueueLength } from './catalog/catalog';
import { stopImageWorker } from './catalog/imageWorkerClient';
import { seed as seedCatalog, priceMarkets, priceSearch, offersQueued, takeOverOldOffers } from './catalog/service';
import { start as startWorldCounts } from './catalog/stats';
import { startRates } from './catalog/prices';
import { openapiSpec } from './apiDocs/openapi';
import { API_VERSION } from './apiDocs/guide';

/** How long open requests get to finish at shutdown (ms) */
const GRACEFUL_SHUTDOWN_MS = 10000;

const app = express();

// Behind a reverse proxy (Caddy/Traefik), use the forwarded client IP for rate limiting
app.set('trust proxy', config.api.trustProxy);

// Middleware
app.use(helmet());
app.use(express.json());
app.use(express.urlencoded({ extended: true }));

// API documentation (public; requests made from it still need an API key)
app.get('/openapi.json', (_req, res) => res.json(openapiSpec));
app.use('/docs', swaggerUi.serve, swaggerUi.setup(openapiSpec, {
  customSiteTitle: 'Fragrance API',
  customCss: '.swagger-ui .topbar { display: none }',
  swaggerOptions: { persistAuthorization: true, tryItOutEnabled: true },
}));
app.get('/', (_req, res) => res.redirect('/docs'));
app.use('/images', imagesRouter);

// Rate limiting
const limiter = rateLimit({
  windowMs: config.rateLimit.windowMs,
  max: config.rateLimit.maxRequests,
  standardHeaders: true,
  handler: (_req, res) => sendError(res, 'Too many requests, please slow down and retry shortly', 429),
});

app.use('/api', limiter);
app.use('/api', apiKeyAuth);

app.get('/health', (_req, res) => {
  try {
    // Public: only what a monitor or a client needs, nothing about the server's setup
    const dbOk = database.healthCheck();
    const uptimeSeconds = process.uptime();
    const uptimeHours = Math.floor(uptimeSeconds / 3600);
    const uptimeMinutes = Math.floor((uptimeSeconds % 3600) / 60);

    res.json({
      status: dbOk ? 'healthy' : 'degraded',
      timestamp: new Date(),
      uptime: {
        seconds: Math.floor(uptimeSeconds),
        readable: `${uptimeHours}h ${uptimeMinutes}m`,
      },
      database: { status: dbOk ? 'ok' : 'error' },
      apiKeyRequired: config.api.apiKeys.length > 0,
      imageQueue: imageQueueLength(),
      // Whose shops prices can be asked of, whether the way to them is open just now, and how many readings wait
      priceMarkets: priceMarkets(),
      // ...and whether prices are also looked for on the web, where that is set up
      priceSearch: priceSearch(),
      priceQueue: offersQueued(),
      apiVersion: API_VERSION,
    });
  } catch (error) {
    logger.error('Health check error:', error);
    res.status(503).json({
      status: 'error',
      timestamp: new Date(),
      error: 'Health check failed',
    });
  }
});

// The API (autocomplete, match, perfume details, prices, brands, rankings, stats)
app.use('/api', simpleRoutes);

// Error handlers
app.use(notFoundHandler);
app.use(errorHandler);

// Global server variable
let server: Server | undefined;

// Graceful shutdown
const gracefulShutdown = async (signal: string) => {
  logger.info(`Received ${signal}, shutting down gracefully...`);

  // Stop accepting new requests
  server?.close(async () => {
    try {
      stopImageWorker();
      database.close();

      logger.info('Graceful shutdown complete');
      process.exit(0);
    } catch (error) {
      logger.error('Error during shutdown:', error);
      process.exit(1);
    }
  });

  // Force shutdown after timeout
  setTimeout(() => {
    logger.error('Could not close connections in time, forcefully shutting down');
    process.exit(1);
  }, GRACEFUL_SHUTDOWN_MS);
};

// Start server
const startServer = async () => {
  try {
    if (config.api.requireApiKey && config.api.apiKeys.length === 0) {
      throw new Error('REQUIRE_API_KEY=true but API_KEYS is empty; refusing to start an open API');
    }
    if (config.api.apiKeys.length === 0) {
      logger.warn('API_KEYS is not set - /api endpoints are open to anyone who can reach this server');
    }

    await database.initialize();
    initCatalog();
    takeOverOldOffers();
    void seedCatalog();
    startWorldCounts();
    startRates();

    const port = config.api.port;
    server = app.listen(port, () => {
      logger.info(`Fragrance API ${API_VERSION} listening on port ${port}`);
    });
  } catch (error) {
    logger.error('Failed to start server:', error);
    process.exit(1);
  }
};

// Handle uncaught exceptions
process.on('uncaughtException', (error) => {
  logger.error('Uncaught Exception:', error);
  process.exit(1);
});

process.on('unhandledRejection', (reason, promise) => {
  logger.error('Unhandled Rejection at:', promise, 'reason:', reason);
  process.exit(1);
});

// Handle shutdown signals
process.on('SIGTERM', () => gracefulShutdown('SIGTERM'));
process.on('SIGINT', () => gracefulShutdown('SIGINT'));

// Start the server
startServer();