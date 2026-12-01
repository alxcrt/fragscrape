import { Request, Response, NextFunction } from 'express';
import { z } from 'zod';
import { ValidationError } from './errorHandler';

type Issue = z.core.$ZodIssue;

const valueAt = (input: unknown, path: PropertyKey[]): unknown => path.reduce<unknown>(
  (value, key) => (value == null ? undefined : (value as Record<PropertyKey, unknown>)[key]),
  input,
);

/**
 * What is wrong with an input, one line per fault ("limit: Too small: expected number to be >=1").
 *
 * An input that may take one of several shapes fails as a whole, with nothing to act on
 * ("Invalid input"). The shape that came nearest says what is wrong instead: the one
 * missing the fewest fields, then the one with the fewest faults. When two shapes are as
 * near, none was meant more than the other and the fault stays the whole's.
 */
export function faults(issues: Issue[], input: unknown, base: PropertyKey[] = []): string[] {
  return issues.flatMap((issue) => {
    const path = [...base, ...issue.path];
    if (issue.code === 'invalid_union' && issue.errors.length > 0) {
      const shapes = issue.errors
        .map((shape) => ({
          shape,
          missing: shape.filter((fault) => valueAt(input, [...path, ...fault.path]) === undefined).length,
        }))
        .sort((a, b) => a.missing - b.missing || a.shape.length - b.shape.length);
      const [nearest, next] = shapes;
      if (!next || nearest.missing < next.missing || nearest.shape.length < next.shape.length) return faults(nearest.shape, input, path);
    }
    return [`${path.join('.')}: ${issue.message}`];
  });
}

function parsed<T>(schema: z.ZodType<T>, input: unknown): T {
  const result = schema.safeParse(input);
  if (result.success) return result.data;
  throw new ValidationError(faults(result.error.issues, input).join(', '));
}

/**
 * Middleware to validate request data against a Zod schema
 */
export function validate(schema: {
  body?: z.ZodType;
  query?: z.ZodType;
  params?: z.ZodType;
}) {
  return (req: Request, _res: Response, next: NextFunction) => {
    try {
      if (schema.body) req.body = parsed(schema.body, req.body);
      if (schema.query) req.query = parsed(schema.query, req.query) as Request['query'];
      if (schema.params) req.params = parsed(schema.params, req.params) as Request['params'];
      next();
    } catch (error) {
      // A schema's own transform refuses with a plain Error ("limit must be between 1 and 50")
      next(error instanceof Error && !(error instanceof ValidationError) ? new ValidationError(error.message) : error);
    }
  };
}
