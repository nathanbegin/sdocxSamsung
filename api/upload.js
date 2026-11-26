// Délivre des jetons pour envoyer le .sdocx directement à Vercel Blob (contourne la limite de 4,5 Mo).
import { handleUpload } from "@vercel/blob/client";

export default async function handler(req, res) {
  if (req.method !== "POST") return res.status(405).end();
  try {
    const json = await handleUpload({
      body: req.body,
      request: req,
      onBeforeGenerateToken: async (pathname) => {
        if (!/^in\/[\w.\- ]{1,120}\.sdocx$/i.test(pathname)) throw new Error("Nom de fichier invalide");
        return {
          allowedContentTypes: ["application/octet-stream"],
          maximumSizeInBytes: 500 * 1024 * 1024,
          addRandomSuffix: true,
        };
      },
      onUploadCompleted: async () => {},
    });
    res.status(200).json(json);
  } catch (e) {
    res.status(400).json({ error: String(e.message || e) });
  }
}
