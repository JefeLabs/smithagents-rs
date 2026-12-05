import ReactMarkdown from "react-markdown";
import { parseExternalUrl } from "./url";

/** Only http(s) links with a host and no credentials are allowed; everything else is plain text. */
export const isSafeHref = (href: string | null | undefined): href is string => parseExternalUrl(href) !== null;

/** Inert Markdown: no raw HTML (no rehype-raw), no images (alt text only), http(s) links only. */
export function Markdown({ text }: { text: string }) {
  return (
    <ReactMarkdown
      urlTransform={(url) => parseExternalUrl(url) ?? ""}
      components={{
        img: ({ alt }) => <span>{alt}</span>,
        a({ href, children }) {
          const safe = parseExternalUrl(href);
          if (!safe) return <span>{children}</span>;
          return (
            <a href={safe} rel="noreferrer noopener" target="_blank" className="underline">
              {children}
            </a>
          );
        },
      }}
    >
      {text}
    </ReactMarkdown>
  );
}
