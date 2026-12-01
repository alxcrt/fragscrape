/**
 * Processes and validates Parfumo URLs
 */
export class UrlProcessor {
  /**
   * Extract year from perfume name if present
   * Returns tuple of [cleanedName, year]
   */
  extractYear(name: string): [string, number | undefined] {
    const yearMatch = name.match(/\b(19|20)\d{2}\b/);
    if (yearMatch) {
      const year = parseInt(yearMatch[0], 10);
      const cleanedName = name.replace(/\s*\d{4}\s*$/, '').trim();
      return [cleanedName, year];
    }
    return [name, undefined];
  }

  /**
   * Clean and capitalize perfume name
   */
  cleanPerfumeName(name: string): string {
    // Remove concentration types, but not when preceded by articles that make them part of the name
    // e.g., keep "Le Parfum" in "Le Mâle Le Parfum" but strip " Eau de Parfum"
    let cleaned = name
      .replace(/\s+(Eau de Parfum|Eau de Toilette|Extrait de Parfum)$/i, '')
      .replace(/(?<!(?:Le|La|The|Il|El|Das|De)\s)(Parfum|Cologne|Extrait)$/i, '')
      .trim();

    // Capitalize first letter of each word
    cleaned = cleaned.split(' ').map(word =>
      word.charAt(0).toUpperCase() + word.slice(1).toLowerCase()
    ).join(' ');

    return cleaned;
  }

  /**
   * Process raw name from URL: extract year, clean, and capitalize
   * Returns tuple of [cleanedName, year]
   */
  processPerfumeName(rawName: string): [string, number | undefined] {
    const name = rawName.replace(/_/g, ' ');
    const [nameWithoutYear, year] = this.extractYear(name);
    const cleanedName = this.cleanPerfumeName(nameWithoutYear);
    return [cleanedName, year];
  }

  parsePerfumeUrl(url: string): { brand: string; name: string; year: number | undefined } | null {
    const urlParts = url.split('/');
    if (urlParts.length < 6) return null;

    const brand = decodeURIComponent(urlParts[4]).replace(/_/g, ' ');
    const [name, year] = this.processPerfumeName(decodeURIComponent(urlParts[5]));
    return { brand, name, year };
  }
}
