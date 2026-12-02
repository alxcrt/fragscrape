/** The settings for shop prices: the market this server sees by itself, and the proxies to others. */
const load = async (env: Record<string, string | undefined>) => {
  const saved = { ...process.env };
  for (const key of ['OFFERS_HOME_MARKET', 'OFFERS_EU_PROXY', 'OFFERS_US_PROXY']) delete process.env[key];
  Object.assign(process.env, env);
  const exit = jest.spyOn(process, 'exit').mockImplementation(((code?: number) => { throw new Error(`exit ${code}`); }) as never);
  const said = jest.spyOn(console, 'error').mockImplementation(() => undefined);
  try {
    let config: typeof import('../src/config/config').default | undefined;
    await jest.isolateModulesAsync(async () => { config = (await import('../src/config/config')).default; });
    return config!.offers;
  } finally {
    exit.mockRestore();
    said.mockRestore();
    process.env = saved;
  }
};

/** What a refused start printed, as far as it can be read */
let printed = '';
/** The settings for prices by web search, loaded afresh with the given environment */
const loadSearch = async (env: Record<string, string | undefined>) => {
  const saved = { ...process.env };
  for (const key of ['AI_GATEWAY_API_KEY', 'PRICE_SEARCH_MODEL']) delete process.env[key];
  Object.assign(process.env, env);
  const exit = jest.spyOn(process, 'exit').mockImplementation(((code?: number) => { throw new Error(`exit ${code}`); }) as never);
  const said = jest.spyOn(console, 'error').mockImplementation((...args: unknown[]) => {
    printed += args.map((arg) => (arg instanceof Error ? `${arg.message} ${JSON.stringify(arg)}` : String(arg))).join(' ');
  });
  try {
    let config: typeof import('../src/config/config').default | undefined;
    await jest.isolateModulesAsync(async () => { config = (await import('../src/config/config')).default; });
    return config!.priceSearch;
  } finally {
    exit.mockRestore();
    said.mockRestore();
    process.env = saved;
  }
};

describe('the settings for prices by web search', () => {
  it('with no key there is no search; the model that reads the results has a default', async () => {
    expect(await loadSearch({})).toEqual({ key: undefined, model: 'google/gemini-3.7-flash' });
    expect((await loadSearch({ AI_GATEWAY_API_KEY: '   ' })).key).toBeUndefined();
  });

  it('take a key and another model', async () => {
    expect(await loadSearch({ AI_GATEWAY_API_KEY: ' key-0123456789abcdefghij ', PRICE_SEARCH_MODEL: 'openai/gpt-6-luna' })).toEqual({ key: 'key-0123456789abcdefghij', model: 'openai/gpt-6-luna' });
  });

  it('refuse to start with a key too short to be one, or a model that is no provider/model, and say why without the key', async () => {
    printed = '';
    await expect(loadSearch({ AI_GATEWAY_API_KEY: 'short-secret' })).rejects.toThrow('exit 1');
    expect(printed).toContain('AI_GATEWAY_API_KEY is too short');
    expect(printed).not.toContain('short-secret');
    printed = '';
    await expect(loadSearch({ PRICE_SEARCH_MODEL: 'gemini flash' })).rejects.toThrow('exit 1');
    expect(printed).toContain('PRICE_SEARCH_MODEL must look like provider/model');
  });
});

describe('the settings for shop prices', () => {
  it('with nothing set: this server sees the US shops, and no other market is reached', async () => {
    expect(await load({})).toEqual({ homeMarket: 'us', proxies: {} });
  });

  it('take a proxy per market, and the home market in either case', async () => {
    expect(await load({ OFFERS_EU_PROXY: ' http://100.68.15.55:13128 ' })).toEqual({ homeMarket: 'us', proxies: { eu: 'http://100.68.15.55:13128' } });
    expect(await load({ OFFERS_HOME_MARKET: 'EU', OFFERS_US_PROXY: 'http://proxy.example:8080' })).toEqual({ homeMarket: 'eu', proxies: { us: 'http://proxy.example:8080' } });
    // An empty setting is no setting
    expect(await load({ OFFERS_EU_PROXY: '' })).toEqual({ homeMarket: 'us', proxies: {} });
  });

  it('refuse to start with a market that is none, a proxy that is no plain address, or a proxy for the home market', async () => {
    await expect(load({ OFFERS_HOME_MARKET: 'asia' })).rejects.toThrow('exit 1');
    for (const proxy of ['100.68.15.55:13128', 'https://proxy.example:8080', 'http://user:secret@proxy.example:8080', 'http://proxy.example', 'http://proxy.example:8080/path']) {
      await expect(load({ OFFERS_EU_PROXY: proxy })).rejects.toThrow('exit 1');
    }
    await expect(load({ OFFERS_US_PROXY: 'http://proxy.example:8080' })).rejects.toThrow('exit 1');
    await expect(load({ OFFERS_HOME_MARKET: 'eu', OFFERS_EU_PROXY: 'http://proxy.example:8080' })).rejects.toThrow('exit 1');
  });
});
