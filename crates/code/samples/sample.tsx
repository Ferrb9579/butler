import { useState, type ReactNode } from "react";

interface Props {
  title: string;
  children?: ReactNode;
}

export function Panel({ title, children }: Props) {
  const [open, setOpen] = useState(true);
  return (
    <section className="panel" aria-label={title}>
      <Header size={2} onClick={() => setOpen(!open)}>
        {title.toUpperCase()}
      </Header>
      {open ? children : null}
    </section>
  );
}
