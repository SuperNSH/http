export interface TokenProvider {
  token(): string | null | Promise<string | null>;
  refresh(): string | null | Promise<string | null>;
}
