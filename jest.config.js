/** @type {import('ts-jest').JestConfigWithTsJest} */
module.exports = {
  testEnvironment: 'node',
  roots: ['<rootDir>/tests'],
  testMatch: ['**/*.test.ts'],
  moduleFileExtensions: ['ts', 'js', 'json'],
  // Jest runs CommonJS: tests and code are compiled to it here, so that `await import()` of
  // a module becomes `require`. The build itself keeps Node's own module resolution
  // (tsconfig.json), which the AI SDK's ES modules need; types are checked by tsconfig.test.json.
  transform: { '^.+\\.ts$': ['ts-jest', { tsconfig: { module: 'commonjs', moduleResolution: 'node10', isolatedModules: true } }] },
  setupFilesAfterEnv: ['<rootDir>/tests/noNetwork.ts'],
  clearMocks: true,
};
