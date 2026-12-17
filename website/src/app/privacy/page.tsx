import type { Metadata } from "next";
import { mdxComponents } from "@/components/mdx-components";
import { renderMarkdown } from "@/lib/render-doc";
import { readPrivacyPolicy } from "@/lib/site";
import { pageMetadata } from "@/lib/seo";

export const metadata: Metadata = pageMetadata(
  "Privacy policy · Yardsort",
  "What the Yardsort service, apps and website keep about you, why, for how long, who processes it, and how to export or delete it.",
  "/privacy",
);

// docs/privacy/policy.md, rendered as it is. The App Store and Google Play link here.
export default async function PrivacyPage() {
  const { title, content } = await renderMarkdown(
    readPrivacyPolicy(),
    mdxComponents,
    "privacy/policy",
  );
  return (
    <article className="mx-auto max-w-[760px] px-5 py-14 md:px-8">
      <h1 className="text-[36px] leading-[1.1] font-medium tracking-[-0.02em]">{title}</h1>
      <div className="prose mt-6 max-w-none">{content}</div>
    </article>
  );
}
