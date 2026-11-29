import { photoBelongs } from '../../src/catalog/normalize';

describe('photoBelongs', () => {
  const p = (path: string | null, name: string, brand: string) => ({ path, name, brand });

  it('recognises a perfume\'s own photo by its file name', () => {
    expect(photoBelongs('perfumes/66/66dd48_aventus-creed_1200.jpg', p('Creed/aventus', 'Aventus', 'Creed'))).toBe('yes');
    expect(photoBelongs('perfumes/fb/fbeede-tobacco-vanille-eau-de-parfum-tom-ford_1200.jpg', p('Tom_Ford/Tobacco_Vanille_Eau_de_Parfum', 'Tobacco Vanille', 'Tom Ford'))).toBe('yes');
    // accents, apostrophes, one-letter names and file names cut off in the middle of a word
    expect(photoBelongs('perfumes/62/627b65-orpheon-eau-de-parfum-diptyque_1200.jpg', p('Diptyque/orpheon-eau-de-parfum', 'Orphéon', 'Diptyque'))).toBe('yes');
    expect(photoBelongs('perfumes/0b/0bf107-y-eau-de-parfum-yves-saint-laurent_1200.jpg', p('Yves_Saint_Laurent/Y_Eau_de_Parfum', 'Y', 'Yves Saint Laurent'))).toBe('yes');
    expect(photoBelongs('perfumes/12/1287ba-la-nuit-de-l-homme-eau-de-toilette-yves-sai_1200.jpg', p('Yves_Saint_Laurent/La_Nuit_de_L_Homme_Eau_de_Toilette', "La Nuit de L'Homme", 'Yves Saint Laurent'))).toBe('yes');
    expect(photoBelongs('perfumes/19/1985f8_rifaaqat-ume-paris-corner_1200.jpg', p('paris-corner/rifaaqat-ume', 'Rifaaqat Ume', 'Paris Corner'))).toBe('yes');
  });

  it('says so when the file name is another perfume\'s', () => {
    expect(photoBelongs('perfumes/0d/0d9e6c-ippi-patchouli-essence-de-parfum-carrement-belle_1200.jpg', p('Creed/aventus', 'Aventus', 'Creed'))).toBe('no');
    // sharing only "eau de parfum" is nothing in common
    expect(photoBelongs('perfumes/d1/d1c626-eternal-solid-blue-eau-de-parfum-risingwave_1200.jpg', p('Tom_Ford/Tobacco_Vanille_Eau_de_Parfum', 'Tobacco Vanille', 'Tom Ford'))).toBe('no');
    // nor is a house word that is no name ("Parfums de ...")
    expect(photoBelongs('perfumes/80/800a3d-eau-de-parfum-les-parfums-de-rosine_1200.jpg', p('Parfums_de_Marly/Delina', 'Delina', 'Parfums de Marly'))).toBe('no');
    expect(photoBelongs('perfumes/48/48b07c-embrace-leighton-denny_1200.jpg', p('Byredo/Gypsy_Water_Eau_de_Parfum', 'Gypsy Water', 'Byredo'))).toBe('no');
  });

  it('is unsure when only the name or only the house is in the file name, or it cannot be read', () => {
    // a house that was renamed, a name spelt differently
    expect(photoBelongs('perfumes/37/37bfe0_baccarat-luxury-concept-perfumes_1200.jpg', p('fleur-de-grasse/baccarat', 'Baccarat', 'Fleur de Grasse'))).toBe('partly');
    expect(photoBelongs('perfumes/e6/e66979_aurom-reef_1200.jpg', p('Reef/aurum', 'Aurum', 'Reef'))).toBe('partly');
    // another perfume of the same house
    expect(photoBelongs('perfumes/49/49a8e0-foxcroft-perfume-solstice-scents_1200.jpg', p('Solstice_Scents/Black_Forest_Eau_de_Parfum', 'Black Forest', 'Solstice Scents'))).toBe('partly');
    expect(photoBelongs('somewhere/else.jpg', p('Creed/aventus', 'Aventus', 'Creed'))).toBe('partly');
    expect(photoBelongs(null, p('Creed/aventus', 'Aventus', 'Creed'))).toBe('partly');
  });
});
