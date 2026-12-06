/** Word lists the made-up world is drawn from. Order matters: it is part of what a seed means. */

const NOTES = [
  'Bergamot', 'Lemon', 'Grapefruit', 'Mandarin Orange', 'Pink Pepper', 'Black Pepper', 'Cardamom', 'Ginger', 'Lavender',
  'Mint', 'Apple', 'Pineapple', 'Blackcurrant', 'Pear', 'Peach', 'Raspberry', 'Neroli', 'Petitgrain', 'Aldehydes', 'Saffron',
  'Rose', 'Jasmine', 'Iris', 'Violet', 'Tuberose', 'Orange Blossom', 'Geranium', 'Ylang-Ylang', 'Lily of the Valley',
  'Cinnamon', 'Nutmeg', 'Clary Sage', 'Rosemary', 'Tea', 'Coffee', 'Cocoa', 'Honey', 'Plum', 'Osmanthus', 'Heliotrope',
  'Sandalwood', 'Cedarwood', 'Vetiver', 'Patchouli', 'Oakmoss', 'Amber', 'Ambroxan', 'Musk', 'Vanilla', 'Tonka Bean',
  'Benzoin', 'Labdanum', 'Leather', 'Oud', 'Incense', 'Myrrh', 'Tobacco', 'Birch', 'Guaiac Wood', 'Cashmere Wood',
  'Sea Notes', 'Fig Leaf', 'Coconut', 'Almond', 'Caramel', 'Praline', 'Rum', 'Whisky', 'Juniper Berries', 'Elemi',
];

const ACCORDS = [
  'Woody', 'Citrus', 'Fresh', 'Spicy', 'Sweet', 'Floral', 'Fruity', 'Powdery', 'Aromatic', 'Green', 'Aquatic', 'Leathery',
  'Smoky', 'Oriental', 'Gourmand', 'Resinous', 'Earthy', 'Creamy', 'Animal', 'Synthetic', 'Chypre', 'Fougere',
];

const PERFUMERS = [
  'Alberto Morillas', 'Olivier Polge', 'Jacques Cavallier', 'Francis Kurkdjian', 'Dominique Ropion', 'Christine Nagel',
  'Jean-Claude Ellena', 'Quentin Bisch', 'Nathalie Lorson', 'Anne Flipo', 'Calice Becker', 'Daniela Andrier',
  'Bertrand Duchaufour', 'Julien Rasquinet', 'Pierre Montale', 'Sophia Grojsman', 'Thierry Wasser', 'Olivier Cresp',
  'Carlos Benaim', 'Aurelien Guichard', 'Marie Salamagne', 'Fabrice Pellegrin', 'Honorine Blanc', 'Luca Maffei',
  'Cecile Zarokian', 'Jordi Fernandez', 'Antoine Maisondieu', 'Shyamala Maisondieu', 'Mathilde Laurent', 'Rodrigo Flores-Roux',
];

/** Shops per market, as an offers page names them (the image's alt text), with their address. */
const SHOPS = {
  us: [
    ['FragranceNet', 'www.fragrancenet.com'], ['FragranceX', 'www.fragrancex.com'], ['Jomashop', 'www.jomashop.com'],
    ['Perfumania', 'perfumania.com'], ['MaxAroma', 'www.maxaroma.com'], ['Sephora (US)', 'www.sephora.com'],
    ['Ulta', 'www.ulta.com'], ['Macys', 'www.macys.com'], ['Nordstrom', 'www.nordstrom.com'], ['Walmart', 'www.walmart.com'],
  ],
  eu: [
    ['Notino', 'www.notino.de'], ['Flaconi', 'www.flaconi.de'], ['Douglas (DE)', 'www.douglas.de'], ['Parfumdreams', 'www.parfumdreams.de'],
    ['Easycosmetic', 'www.easycosmetic.de'], ['Parfumgroup', 'www.parfumgroup.de'], ['Sephora (FR)', 'www.sephora.fr'],
    ['Nocibe', 'www.nocibe.fr'], ['Parfimo', 'www.parfimo.de'], ['Galaxus', 'www.galaxus.de'], ['Brasty', 'www.brasty.de'],
    ['Deloox', 'www.deloox.de'],
  ],
};

const COUNTRIES = [
  'France', 'United States', 'Italy', 'United Arab Emirates', 'United Kingdom', 'Germany', 'Spain', 'Japan', 'Russia',
  'Brazil', 'Netherlands', 'Switzerland', 'Saudi Arabia', 'Sweden', 'Canada', 'Poland', 'Australia', 'India', 'Turkey', 'Oman',
];

/** Currencies of the bank's daily file, with a plausible rate per euro. */
const RATES = [
  ['USD', 1.1642], ['JPY', 176.83], ['BGN', 1.9558], ['CZK', 24.512], ['DKK', 7.4638], ['GBP', 0.8731], ['HUF', 389.15],
  ['PLN', 4.2371], ['RON', 5.0912], ['SEK', 10.9435], ['CHF', 0.9312], ['ISK', 146.4], ['NOK', 11.726], ['TRY', 49.5712],
  ['AUD', 1.7612], ['BRL', 6.3178], ['CAD', 1.6204], ['CNY', 8.2411], ['HKD', 9.0563], ['IDR', 19421.5], ['ILS', 3.8266],
  ['INR', 103.541], ['KRW', 1689.12], ['MXN', 21.3345], ['MYR', 4.8127], ['NZD', 2.0143], ['PHP', 68.214], ['SGD', 1.5089],
  ['THB', 37.642], ['ZAR', 19.8832],
];

/** Parts for the names of houses nobody has heard of. */
const HOUSE_PARTS = {
  lead: ['Maison', 'Atelier', 'Casa', 'Studio', 'Officine', 'House of', 'Les Parfums de', 'Laboratorio', 'Parfums', 'Essenza'],
  tail: ['Parfums', 'Perfumes', 'Paris', 'Fragrances', 'Milano', 'Collection', 'Privée', 'London', 'Profumi', 'Beauty'],
  start: ['Al', 'Bel', 'Cor', 'Dar', 'El', 'Fen', 'Gal', 'Hal', 'Is', 'Jor', 'Kal', 'Lor', 'Mar', 'Nor', 'Or', 'Pel', 'Quin', 'Ros',
    'Sal', 'Tor', 'Ul', 'Val', 'Wes', 'Xan', 'Yor', 'Zel', 'Bri', 'Cla', 'Dre', 'Fio', 'Gré', 'Thé', 'Sév', 'Mô'],
  middle: ['a', 'e', 'i', 'o', 'u', 'an', 'en', 'in', 'on', 'ar', 'er', 'or', 'el', 'il', 'ia', 'io', 'au', 'é', 'è', 'ô'],
  end: ['ra', 'ne', 'ti', 'vo', 'lle', 'nde', 'sso', 'ris', 'mont', 'val', 'tane', 'rin', 'lys', 'dor', 'zane', 'qua', 'né', 'viste',
    'bella', 'cour', 'ville', 'stra', 'nova', 'lux'],
};

module.exports = { NOTES, ACCORDS, PERFUMERS, SHOPS, COUNTRIES, RATES, HOUSE_PARTS };
