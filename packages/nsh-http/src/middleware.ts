export interface HttpRequest {
  method: string;
  url: string;
  headers: Record<string, string>;
  body?: BodyInit | null;
  signal?: AbortSignal;
}

export type Middleware = (
  request: HttpRequest,
  next: (request: HttpRequest) => Promise<Response>,
) => Promise<Response>;

export function composeMiddleware(
  middlewares: Middleware[],
  endpoint: (request: HttpRequest) => Promise<Response>,
): (request: HttpRequest) => Promise<Response> {
  return middlewares.reduceRight<(request: HttpRequest) => Promise<Response>>(
    (next, middleware) => (request) => middleware(request, next),
    endpoint,
  );
}
