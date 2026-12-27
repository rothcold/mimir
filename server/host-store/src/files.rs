use crate::{
    DeviceScope, Error, Integration, Result, Store,
    delivery::{active_claim, wire_active_claim},
};
use postgres::{Row, Transaction};
use rothcold_noise_protocol::Attachment;
use uuid::Uuid;

/// Metadata from the trusted listener after actual byte/type inspection and size validation.
/// Blob paths are always private UUID-derived paths owned by the listener, never filenames.
pub struct Upload<'a> {
    pub id: Uuid,
    pub filename: &'a str,
    pub mime: &'a str,
    pub kind: &'a str,
    pub size: u64,
}

impl Store {
    /// A bounded temporary write or cancellation for a device upload, not publication.
    pub fn with_device_upload_step<T>(
        &mut self,
        scope: &DeviceScope,
        step: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.with_device(scope, |_| step())
    }

    /// A bounded temporary write or cancellation for a consumer avatar upload.
    pub fn with_integration_upload_step<T>(
        &mut self,
        integration: &Integration,
        step: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.with_integration(integration, false, |_, _| step())
    }

    /// Finalize staged bytes while device authorization is fenced against revocation.
    /// `publish` must atomically move to the private UUID path, without replacing any blob.
    /// On a failed commit the listener must not serve an unreferenced private blob.
    pub fn stage_attachment(
        &mut self,
        scope: &DeviceScope,
        avatar: bool,
        upload: Upload<'_>,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<Attachment> {
        self.with_device(scope, |tx| {
            let value = insert(
                tx,
                Some(scope.id),
                None,
                if avatar { "avatar" } else { "turn" },
                upload,
            )?;
            publish()?;
            Ok(value)
        })
    }

    /// Finish a consumer avatar upload only if its original grant and connection still hold.
    pub fn stage_backend_avatar(
        &mut self,
        integration: &Integration,
        upload: Upload<'_>,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<Attachment> {
        self.with_integration(integration, false, |tx, i| {
            let value = insert(
                tx,
                None,
                Some((i.generation, i.epoch)),
                "backend_avatar",
                upload,
            )?;
            publish()?;
            Ok(value)
        })
    }

    /// Call on each authenticated transfer step, not merely at stream establishment.
    pub fn with_device_attachment<T>(
        &mut self,
        scope: &DeviceScope,
        id: Uuid,
        step: impl FnOnce(Attachment) -> Result<T>,
    ) -> Result<T> {
        self.with_device(scope, |tx| {
            let row = tx.query_opt("SELECT id,filename,mime,kind,size FROM host_attachments WHERE id=$1 AND (device=$2 OR purpose='knowledge' OR turn IS NOT NULL OR EXISTS(SELECT 1 FROM host_identities i WHERE i.avatar=$1) OR EXISTS(SELECT 1 FROM host_backend_profiles b WHERE b.avatar=$1) OR EXISTS(SELECT 1 FROM ma_attachments WHERE id=$1) OR EXISTS(SELECT 1 FROM ma_avatars WHERE id=$1))", &[&id,&scope.id])?.ok_or(Error::Missing)?;
            step(attachment(&row))
        })
    }

    /// Fences every claimed file step against both consumer replacement and grant revocation.
    pub fn with_claim_attachment<T>(
        &mut self,
        integration: &Integration,
        turn: Uuid,
        claim: Uuid,
        id: Uuid,
        step: impl FnOnce(Attachment) -> Result<T>,
    ) -> Result<T> {
        self.with_integration(integration, false, |tx, integration| {
            active_claim(tx, integration, turn, claim, false)?;
            step(claim_attachment(tx, turn, id)?)
        })
    }
    pub fn with_wire_attachment<T>(
        &mut self,
        integration: &Integration,
        turn: Uuid,
        id: Uuid,
        step: impl FnOnce(Attachment) -> Result<T>,
    ) -> Result<T> {
        self.with_integration(integration, false, |tx, i| {
            wire_active_claim(tx, i, turn, false)?;
            step(claim_attachment(tx, turn, id)?)
        })
    }
}

fn claim_attachment(tx: &mut Transaction<'_>, turn: Uuid, id: Uuid) -> Result<Attachment> {
    let row = tx.query_opt("SELECT id,filename,mime,kind,size FROM host_attachments WHERE id=$1 AND turn=$2 AND purpose='turn'", &[&id,&turn])?.ok_or(Error::Missing)?;
    Ok(attachment(&row))
}

pub(crate) fn insert(
    tx: &mut Transaction<'_>,
    device: Option<Uuid>,
    lease: Option<(i64, i64)>,
    purpose: &str,
    upload: Upload<'_>,
) -> Result<Attachment> {
    let max = if purpose == "turn" {
        25 * 1024 * 1024
    } else {
        5 * 1024 * 1024
    };
    if upload.size == 0 || upload.size > max {
        return Err(Error::Limit);
    }
    if upload.filename.is_empty()
        || upload.filename.chars().count() > 255
        || upload.filename.chars().any(char::is_control)
        || !matches!(
            (upload.kind, upload.mime),
            ("file", "application/octet-stream")
                | (
                    "image",
                    "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                )
                | (
                    "video",
                    "video/mp4" | "video/webm" | "video/ogg" | "video/quicktime"
                )
                | (
                    "audio",
                    "audio/mpeg"
                        | "audio/mp4"
                        | "audio/ogg"
                        | "audio/wav"
                        | "audio/webm"
                        | "audio/flac"
                        | "audio/aac"
                )
        )
        || (purpose != "turn" && upload.kind != "image")
    {
        return Err(Error::Invalid("Invalid attachment metadata"));
    }
    // The device and Hermes publication paths both hold the workspace lock here.
    // Count staged rows as well as files linked to a turn, avatar or profile.
    let used: i64 = tx
        .query_one(
            "SELECT COALESCE(sum(size),0)::bigint FROM host_attachments",
            &[],
        )?
        .get(0);
    if used > (1_i64 << 30) - upload.size as i64 {
        return Err(Error::Limit);
    }
    let row = tx.query_opt("INSERT INTO host_attachments(id,device,generation,upload_epoch,purpose,filename,mime,kind,size) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT DO NOTHING RETURNING id,filename,mime,kind,size", &[&upload.id,&device,&lease.map(|v| v.0),&lease.map(|v| v.1),&purpose,&upload.filename,&upload.mime,&upload.kind,&(upload.size as i64)])?.ok_or(Error::Conflict("Attachment identifier already exists"))?;
    Ok(attachment(&row))
}

pub(crate) fn link(
    tx: &mut Transaction<'_>,
    device: Uuid,
    turn: Uuid,
    files: &[Uuid],
) -> Result<()> {
    for (position, file) in files.iter().enumerate() {
        if tx.execute("UPDATE host_attachments SET turn=$1,position=$2 WHERE id=$3 AND device=$4 AND purpose='turn' AND turn IS NULL", &[&turn,&(position as i16),&file,&device])? != 1 {
            return Err(Error::Conflict("Attachment is not staged for this device"));
        }
    }
    Ok(())
}

pub(crate) fn attachments(tx: &mut Transaction<'_>, turn: Uuid) -> Result<Vec<Attachment>> {
    Ok(tx.query("SELECT id,filename,mime,kind,size FROM host_attachments WHERE turn=$1 ORDER BY position", &[&turn])?.iter().map(attachment).collect())
}
pub(crate) fn attachment(row: &Row) -> Attachment {
    Attachment {
        id: row.get::<_, Uuid>("id").to_string(),
        filename: row.get("filename"),
        mime: row.get("mime"),
        kind: row.get("kind"),
        size: row.get::<_, i64>("size") as u64,
    }
}
