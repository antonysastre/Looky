export interface Job {
  id: number;
  title: string;
  detail: string;
  progress: number;
  status: "running" | "queued" | "cancelling" | "done" | "failed" | "cancelled";
  output?: string;
  error?: string;
}

interface Row {
  el: HTMLElement;
  bar: HTMLProgressElement;
  status: HTMLElement;
  show: HTMLButtonElement;
  cancel: HTMLButtonElement;
}

export class Jobs {
  private jobs: Job[] = [];
  private rows = new Map<number, Row>();
  private nextId = 1;

  constructor(
    private button: HTMLButtonElement,
    private count: HTMLElement,
    private panel: HTMLElement,
    private list: HTMLElement,
    clear: HTMLButtonElement,
    private onShow: (job: Job) => void,
    private onCancel: (job: Job) => void,
  ) {
    button.addEventListener("click", () => this.toggle());
    clear.addEventListener("click", () => this.clearFinished());
  }

  get isOpen() {
    return !this.panel.hidden;
  }

  toggle(open = this.panel.hidden) {
    this.panel.hidden = !open;
    this.button.setAttribute("aria-expanded", String(open));
  }

  add(title: string, detail: string) {
    const job: Job = { id: this.nextId++, title, detail, progress: 0, status: "running" };
    this.jobs.unshift(job);
    const row = this.createRow(job);
    this.rows.set(job.id, row);
    this.list.prepend(row.el);
    this.sync(job);
    return job;
  }

  progress(id: number, progress: number) {
    const job = this.jobs.find((j) => j.id === id);
    if (!job || job.status !== "running") return;
    job.progress = Math.max(job.progress, progress);
    this.sync(job);
  }

  queued(id: number, queued: boolean) {
    const job = this.jobs.find((j) => j.id === id);
    if (!job || !this.isCancellable(job)) return;
    job.status = queued ? "queued" : "running";
    this.sync(job);
  }

  finish(job: Job, output: string) {
    job.status = "done";
    job.progress = 1;
    job.output = output;
    this.sync(job);
  }

  cancelling(job: Job) {
    if (!this.isCancellable(job)) return;
    job.status = "cancelling";
    this.sync(job);
  }

  cancelled(job: Job) {
    job.status = "cancelled";
    this.sync(job);
  }

  fail(job: Job, error: string) {
    job.status = "failed";
    job.error = error;
    this.sync(job);
  }

  private clearFinished() {
    this.jobs = this.jobs.filter((job) => {
      if (this.isActive(job)) return true;
      this.rows.get(job.id)?.el.remove();
      this.rows.delete(job.id);
      return false;
    });
    this.syncButton();
    if (!this.jobs.length) this.toggle(false);
  }

  private isCancellable(job: Job) {
    return job.status === "running" || job.status === "queued";
  }

  private isActive(job: Job) {
    return this.isCancellable(job) || job.status === "cancelling";
  }

  private createRow(job: Job): Row {
    const el = document.createElement("li");
    el.className = "job";
    const title = document.createElement("p");
    title.className = "job-title";
    title.textContent = job.title;
    const detail = document.createElement("p");
    detail.className = "job-detail";
    detail.textContent = job.detail;
    const bar = document.createElement("progress");
    bar.max = 1;
    bar.setAttribute("aria-label", `${job.title} progress`);
    const status = document.createElement("p");
    status.className = "job-status";
    const show = document.createElement("button");
    show.className = "job-show";
    show.textContent = "Show";
    show.addEventListener("click", () => this.onShow(job));
    const cancel = document.createElement("button");
    cancel.className = "job-cancel";
    cancel.textContent = "Cancel";
    cancel.setAttribute("aria-label", `Cancel ${job.title}`);
    cancel.addEventListener("click", () => this.onCancel(job));
    el.append(title, detail, bar, status, show, cancel);
    return { el, bar, status, show, cancel };
  }

  private sync(job: Job) {
    const row = this.rows.get(job.id);
    if (row) {
      row.el.dataset.status = job.status;
      row.bar.value = job.progress;
      row.bar.hidden = !this.isActive(job);
      row.show.hidden = job.status !== "done";
      row.cancel.hidden = !this.isCancellable(job);
      row.status.textContent = {
        running: `${Math.round(job.progress * 100)}%`,
        queued: "Queued",
        cancelling: "Cancelling…",
        done: "Done",
        failed: `Failed: ${job.error}`,
        cancelled: "Cancelled",
      }[job.status];
    }
    this.syncButton();
  }

  private syncButton() {
    const running = this.jobs.filter((j) => this.isActive(j));
    this.button.hidden = !this.jobs.length;
    this.count.hidden = !running.length;
    this.count.textContent = String(running.length);
    const average = running.reduce((sum, j) => sum + j.progress, 0) / (running.length || 1);
    this.button.style.setProperty("--progress", String(running.length ? average : 0));
    this.button.classList.toggle("running", running.length > 0);
    this.button.dataset.tip = running.length
      ? `${running.length} running · ${Math.round(average * 100)}%`
      : "Jobs";
  }
}
