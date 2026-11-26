// Délivre des URL présignées pour envoyer le .sdocx directement à Vercel Blob (contourne la limite de 4,5 Mo).
// Utilise l'authentification OIDC du projet (BLOB_STORE_ID), pas besoin de BLOB_READ_WRITE_TOKEN.
import { handleUploadPresigned } from "@vercel/blob/client";
import { issueSignedToken } from "@vercel/blob";

export default async function handler(req, res) {
  if (req.method !== "POST") return res.status(405).end();
  try {
    const json = await handleUploadPresigned({
      body: req.body,
      request: req,
      getSignedToken: async (pathname) => {
        if (!/^in\/[\w.\- ]{1,120}\.sdocx$/i.test(pathname)) throw new Error("Nom de fichier invalide");
        return {
          token: await issueSignedToken({
            pathname,
            operations: ["put"],
            maximumSizeInBytes: 500 * 1024 * 1024,
          }),
          urlOptions: { addRandomSuffix: true },
        };
      },
    });
    res.status(200).json(json);
  } catch (e) {
    console.error("upload error", e);
    res.status(400).json({ error: String(e.message || e) });
  }
}
