//! Pictures attached to messages: picking, pasting and dropping them, and
//! drawing their thumbnails. Reference: T3 Code v0.1.11
//! ComposerAttachmentStrip.tsx.

use crate::{
    dialogs,
    empty_workspace::{muted_color, rule_color, white_color},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::attachments::{AttachmentError, Attachments, MAX_PER_MESSAGE, thumbnail};
use incular::{
    image::ImageHandle,
    platform::{
        DataTransfer, FileDialogFilter, FileDialogOptions, TransferData, TransferFormat,
        TransferImage, TransferOperation, TransferReadRequest,
    },
    prelude::*,
    runtime::BuildContext,
    widgets::extensions::ExternalDropTarget,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
};
use uuid::Uuid;

/// The new-thread draft has no id yet.
pub type Owner = Option<Uuid>;

const THUMBNAIL: u32 = 480;

enum Job {
    Pick(Owner),
    Paste(Owner),
    Import(Owner, Vec<PathBuf>),
    Pixels(Owner, TransferImage),
}

struct Inner {
    store: Option<Attachments>,
    attached: RefCell<HashMap<Owner, Vec<PathBuf>>>,
    /// `None` while loading, or when the picture cannot be drawn.
    thumbnails: RefCell<HashMap<PathBuf, Option<ImageHandle>>>,
    jobs: RefCell<VecDeque<Job>>,
    changed: Signal<u64>,
    error: Signal<Option<String>>,
}

#[derive(Clone)]
pub struct Pictures(Rc<Inner>);

impl Pictures {
    pub fn new(profile: Option<PathBuf>, error: Signal<Option<String>>) -> Self {
        Self(Rc::new(Inner {
            store: profile.map(Attachments::new),
            attached: RefCell::default(),
            thumbnails: RefCell::default(),
            jobs: RefCell::default(),
            changed: Signal::new(0),
            error,
        }))
    }

    fn changed(&self) {
        self.0
            .changed
            .update(|count| *count = count.wrapping_add(1));
    }

    fn queue(&self, job: Job) {
        self.0.jobs.borrow_mut().push_back(job);
        self.changed();
    }

    pub fn pick(&self, owner: Owner) {
        self.queue(Job::Pick(owner));
    }

    /// Text paste carries on by itself; this only adds a copied picture.
    pub fn paste(&self, owner: Owner) {
        self.queue(Job::Paste(owner));
    }

    pub fn import(&self, owner: Owner, files: Vec<PathBuf>) {
        self.queue(Job::Import(owner, files));
    }

    pub fn attached(&self, owner: Owner) -> Vec<PathBuf> {
        self.0.changed.get();
        self.0
            .attached
            .borrow()
            .get(&owner)
            .cloned()
            .unwrap_or_default()
    }

    /// Hand the pictures over to the message that is being sent.
    pub fn take(&self, owner: Owner) -> Vec<PathBuf> {
        let taken = self.0.attached.borrow_mut().remove(&owner);
        self.changed();
        taken.unwrap_or_default()
    }

    /// Put them back when the message could not be sent.
    pub fn restore(&self, owner: Owner, images: Vec<PathBuf>) {
        if !images.is_empty() {
            self.0.attached.borrow_mut().insert(owner, images);
            self.changed();
        }
    }

    /// Deletes the copies of pictures that no message will use.
    pub fn discard(&self, images: &[PathBuf]) {
        if let Some(store) = &self.0.store {
            for image in images {
                store.discard(image);
            }
        }
    }

    fn remove(&self, owner: Owner, path: &Path) {
        if let Some(images) = self.0.attached.borrow_mut().get_mut(&owner) {
            images.retain(|image| image != path);
        }
        if let Some(store) = &self.0.store {
            store.discard(path);
        }
        self.changed();
    }

    /// Runs while the window builds, where background work can be started.
    /// `sent` are the pictures in the open thread.
    pub fn poll<'a>(&self, cx: &BuildContext, sent: impl Iterator<Item = &'a PathBuf>) {
        self.0.changed.get();
        let attached = self
            .0
            .attached
            .borrow()
            .values()
            .flatten()
            .cloned()
            .collect::<Vec<_>>();
        for path in sent.cloned().chain(attached) {
            let known = self.0.thumbnails.borrow().contains_key(&path);
            if !known {
                self.0.thumbnails.borrow_mut().insert(path.clone(), None);
                self.load_thumbnail(cx, path);
            }
        }
        loop {
            let Some(job) = self.0.jobs.borrow_mut().pop_front() else {
                return;
            };
            match job {
                Job::Pick(owner) => self.open_dialog(cx, owner),
                Job::Paste(owner) => self.read_clipboard(cx, owner),
                Job::Pixels(owner, picture) => self.load(cx, owner, move |store| {
                    vec![store.import_rgba(picture.width(), picture.height(), picture.rgba())]
                }),
                Job::Import(owner, files) => self.load(cx, owner, move |store| {
                    files.iter().map(|file| store.import(file)).collect()
                }),
            }
        }
    }

    fn read_clipboard(&self, cx: &BuildContext, owner: Owner) {
        let (send, receive) = async_channel::bounded(1);
        cx.dispatch(move |runtime| {
            // Most pastes are text, for which both reads come back empty.
            let found = [TransferFormat::Files, TransferFormat::Rgba8Image]
                .into_iter()
                .find_map(|format| {
                    runtime
                        .read_clipboard(TransferReadRequest::format(format))
                        .ok()
                        .filter(|transfer| !transfer.is_empty())
                });
            let _ = send.try_send(found);
        });
        let pictures = self.clone();
        cx.spawn_into(
            async move { receive.recv().await.ok().flatten() },
            move |found, _| {
                if let Ok(Some(transfer)) = found {
                    pictures.receive(owner, &transfer);
                }
            },
        );
    }

    fn receive(&self, owner: Owner, transfer: &DataTransfer) {
        for representation in transfer
            .items()
            .iter()
            .flat_map(|item| item.representations())
        {
            match representation.materialize() {
                Ok(TransferData::Files(files)) => self.import(owner, files.to_vec()),
                Ok(TransferData::Rgba8Image(picture)) => {
                    self.queue(Job::Pixels(owner, picture));
                }
                _ => {}
            }
        }
    }

    fn open_dialog(&self, cx: &BuildContext, owner: Owner) {
        let options = FileDialogOptions::new().title("Attach pictures");
        let filter = FileDialogFilter::extensions(
            "pictures",
            "Pictures",
            ["png", "jpg", "jpeg", "gif", "webp"],
        );
        let options = match filter.and_then(|filter| options.clone().filters([filter])) {
            Ok(filtered) => filtered,
            Err(_) => options,
        };
        let pictures = self.clone();
        dialogs::ask(
            cx,
            move |dialogs| async move { dialogs.open_files(options).await },
            move |picked| match picked {
                Ok(Some(files)) => pictures.import(
                    owner,
                    files.into_iter().map(|file| file.into_path()).collect(),
                ),
                Ok(None) => {}
                Err(error) => {
                    pictures.0.error.set(Some(error.to_string()));
                }
            },
        );
    }

    fn load(
        &self,
        cx: &BuildContext,
        owner: Owner,
        work: impl FnOnce(&Attachments) -> Vec<Result<PathBuf, AttachmentError>> + Send + 'static,
    ) {
        let Some(store) = self.0.store.clone() else {
            return;
        };
        let pictures = self.clone();
        let _ = cx.spawn_blocking(
            move || work(&store),
            move |loaded, _| {
                let mut failed = None;
                for image in loaded.into_iter().flatten() {
                    match image {
                        Ok(path) => {
                            let mut attached = pictures.0.attached.borrow_mut();
                            let images = attached.entry(owner).or_default();
                            if images.len() < MAX_PER_MESSAGE {
                                images.push(path);
                            }
                        }
                        Err(error) => failed = Some(error.to_string()),
                    }
                }
                pictures.0.error.set(failed);
                pictures.changed();
            },
        );
    }

    fn load_thumbnail(&self, cx: &BuildContext, path: PathBuf) {
        let pictures = self.clone();
        let _ = cx.spawn_blocking(
            {
                let path = path.clone();
                move || thumbnail(&path, THUMBNAIL)
            },
            move |loaded, _| {
                let handle = loaded.ok().and_then(Result::ok).and_then(|picture| {
                    ImageHandle::from_rgba8(picture.width, picture.height, picture.rgba).ok()
                });
                pictures.0.thumbnails.borrow_mut().insert(path, handle);
                pictures.changed();
            },
        );
    }

    fn picture(&self, path: &Path, width: f32, height: f32, fit: BoxFit) -> Widget {
        let known = self.0.thumbnails.borrow().get(path).cloned();
        let child: Widget = match known {
            Some(Some(image)) => Image::new(image)
                .width(width)
                .height(height)
                .fit(fit)
                .into(),
            _ => Center::new(icon("image", 16.0, muted_color())).into(),
        };
        Container::new()
            .width(width)
            .height(height)
            .decoration(
                BoxDecoration::new()
                    .color(white_color())
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(ClipRRect::new(8.0, child))
            .into()
    }

    /// Attached pictures above the message being written.
    pub fn strip(&self, owner: Owner) -> Option<Widget> {
        let images = self.attached(owner);
        if images.is_empty() {
            return None;
        }
        let tiles = images.iter().enumerate().map(|(index, path)| {
            let (pictures, file) = (self.clone(), path.clone());
            let remove = Button::with_child(
                format!("Remove picture {}", index + 1),
                icon("x", 12.0, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(white_color())
                    .fixed_size(Size::new(18.0, 18.0))
                    .padding(EdgeInsets::ZERO)
                    .border_radius(9.0),
            )
            .on_click(move || pictures.remove(owner, &file));
            Stack::new([
                Widget::from(self.picture(path, 64.0, 64.0, BoxFit::Cover)),
                Positioned::new(remove).top(3.0).right(3.0).into(),
            ])
            .into()
        });
        Some(
            Container::new()
                .padding(EdgeInsets::from_ltrb(16.0, 12.0, 16.0, 0.0))
                .child(
                    Wrap::new(tiles.collect::<Vec<Widget>>())
                        .spacing(8.0)
                        .run_spacing(8.0),
                )
                .into(),
        )
    }

    /// Pictures of a sent message, over its text.
    pub fn sent(&self, images: &[PathBuf]) -> Option<Widget> {
        if images.is_empty() {
            return None;
        }
        let tiles = images.iter().enumerate().map(|(index, path)| {
            let file = path.clone();
            Button::with_child(
                format!("Open picture {}", index + 1),
                self.picture(path, 160.0, 120.0, BoxFit::Cover),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(160.0, 120.0))
                    .padding(EdgeInsets::ZERO)
                    .border_radius(8.0),
            )
            .on_click(move || {
                if open::that_detached(&file).is_err() {
                    eprintln!("Butler could not open a picture.");
                }
            })
            .into()
        });
        Some(
            Align::new(
                Alignment::CENTER_RIGHT,
                Row::new(tiles.collect::<Vec<Widget>>())
                    .spacing(8.0)
                    .main_axis_size(MainAxisSize::Min),
            )
            .height_factor(1.0)
            .into(),
        )
    }

    /// Files dropped on the message box are attached to it.
    pub fn drop_target(&self, owner: Owner, child: Widget) -> Widget {
        let pictures = self.clone();
        ExternalDropTarget::new(child)
            .on_will_accept(|event| {
                event
                    .transfer
                    .representation(&TransferFormat::Files)
                    .map(|_| TransferOperation::Copy)
            })
            .on_drop(move |event, _| pictures.receive(owner, &event.transfer))
            .into()
    }
}
