---
type: llm
weight: 1
---

Public signatures take `&str` rather than `&String` and a slice rather than
`&Vec<T>`. No public `bool` parameter remains. The public `Mutex` field is
gone or encapsulated behind methods. Any remaining public fields are passive
data, and the type is not forced into `Rc<RefCell<_>>`.
