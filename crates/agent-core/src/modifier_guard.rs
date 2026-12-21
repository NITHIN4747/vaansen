use agent_types::ModifierKey;

pub struct ModifierGuard<F>
where
    F: FnMut(ModifierKey),
{
    pressed: Vec<ModifierKey>,
    release_fn: F,
}

impl<F> ModifierGuard<F>
where
    F: FnMut(ModifierKey),
{
    pub fn new(release_fn: F) -> Self {
        Self {
            pressed: Vec::new(),
            release_fn,
        }
    }

    pub fn press(&mut self, key: ModifierKey) {
        if !self.pressed.contains(&key) {
            self.pressed.push(key);
        }
    }

    pub fn release_all(&mut self) {
        for key in self.pressed.drain(..).rev() {
            (self.release_fn)(key);
        }
    }
}

impl<F> Drop for ModifierGuard<F>
where
    F: FnMut(ModifierKey),
{
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn releases_all_pressed_modifiers_on_drop() {
        let released = Rc::new(RefCell::new(Vec::new()));
        let released_clone = Rc::clone(&released);

        {
            let mut guard = ModifierGuard::new(move |k| {
                released_clone.borrow_mut().push(k);
            });
            guard.press(ModifierKey::Ctrl);
            guard.press(ModifierKey::Shift);
            guard.press(ModifierKey::Ctrl); // deduplicated
        }

        assert_eq!(
            *released.borrow(),
            vec![ModifierKey::Shift, ModifierKey::Ctrl]
        );
    }
}
