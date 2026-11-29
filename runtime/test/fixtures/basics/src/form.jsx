import { Action, ActionPanel, Form, showToast, Toast } from "@raycast/api";
import { useEffect, useRef } from "react";

export default function Command() {
  const nameRef = useRef(null);
  useEffect(() => {
    nameRef.current?.focus();
  }, []);

  async function submit(values) {
    await showToast({
      style: Toast.Style.Success,
      title: "Submitted",
      message: JSON.stringify(values),
      primaryAction: { title: "Undo", onAction: (toast) => console.log(`toast action ran: ${toast.title}`) },
    });
  }

  return (
    <Form
      navigationTitle="Profile"
      actions={
        <ActionPanel>
          <Action.SubmitForm title="Save" onSubmit={submit} />
        </ActionPanel>
      }
    >
      <Form.TextField id="name" title="Name" placeholder="Your name" storeValue ref={nameRef} />
      <Form.Dropdown id="language" title="Language" defaultValue="en">
        <Form.Dropdown.Item value="en" title="English" />
        <Form.Dropdown.Item value="es" title="Español" />
      </Form.Dropdown>
      <Form.Checkbox id="subscribe" label="Subscribe to news" defaultValue={false} />
      <Form.DatePicker id="when" title="When" type={Form.DatePicker.Type.Date} />
    </Form>
  );
}
