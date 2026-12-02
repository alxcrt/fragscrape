const GENDERS = ['male', 'female', 'unisex'] as const;

/** The gender, when it is one of the three the API knows */
export function validateGender(gender: string | null | undefined): (typeof GENDERS)[number] | undefined {
  return GENDERS.find((known) => known === gender);
}
