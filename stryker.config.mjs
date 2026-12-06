import { availableParallelism } from 'node:os';

export default {
  testRunner: 'jest',
  checkers: ['typescript'],
  coverageAnalysis: 'perTest',
  concurrency: Math.min(6, availableParallelism()),
  mutate: ['src/catalog/readings.ts', 'src/catalog/markets.ts', 'src/catalog/prices.ts'],
  reporters: ['clear-text', 'progress', 'html', 'json'],
  thresholds: { break: 97.5 },
};
