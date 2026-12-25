//! The condition of a command: flags with `and`, `or`, `not` and parentheses.

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum When {
    #[default]
    Always,
    Flag(String),
    Not(Box<When>),
    And(Box<When>, Box<When>),
    Or(Box<When>, Box<When>),
}

impl When {
    /// Reads a condition; the error says what is wrong with it. An empty one always holds.
    pub fn parse(text: &str) -> Result<When, String> {
        let spaced = text.replace('(', " ( ").replace(')', " ) ");
        let words: Vec<&str> = spaced.split_whitespace().collect();
        if words.is_empty() {
            return Ok(When::Always);
        }
        let mut reader = Reader { words: &words };
        let when = reader.any()?;
        match reader.words.first() {
            Some(word) => Err(format!("`{word}` is not expected there")),
            None => Ok(when),
        }
    }

    pub fn holds(&self, flag: &dyn Fn(&str) -> bool) -> bool {
        match self {
            When::Always => true,
            When::Flag(name) => flag(name),
            When::Not(a) => !a.holds(flag),
            When::And(a, b) => a.holds(flag) && b.holds(flag),
            When::Or(a, b) => a.holds(flag) || b.holds(flag),
        }
    }

    /// Every flag in it.
    pub fn flags(&self) -> Vec<&str> {
        match self {
            When::Always => Vec::new(),
            When::Flag(name) => vec![name],
            When::Not(a) => a.flags(),
            When::And(a, b) | When::Or(a, b) => [a.flags(), b.flags()].concat(),
        }
    }

    pub fn names(&self, flag: &str) -> bool {
        self.flags().contains(&flag)
    }

    pub fn is_always(&self) -> bool {
        *self == When::Always
    }
}

struct Reader<'a> {
    words: &'a [&'a str],
}

impl Reader<'_> {
    fn next_is(&mut self, word: &str) -> bool {
        let there = self.words.first() == Some(&word);
        if there {
            self.words = &self.words[1..];
        }
        there
    }

    fn any(&mut self) -> Result<When, String> {
        let mut out = self.all()?;
        while self.next_is("or") {
            out = When::Or(Box::new(out), Box::new(self.all()?));
        }
        Ok(out)
    }

    fn all(&mut self) -> Result<When, String> {
        let mut out = self.one()?;
        while self.next_is("and") {
            out = When::And(Box::new(out), Box::new(self.one()?));
        }
        Ok(out)
    }

    fn one(&mut self) -> Result<When, String> {
        if self.next_is("not") {
            return Ok(When::Not(Box::new(self.one()?)));
        }
        if self.next_is("(") {
            let inside = self.any()?;
            return match self.next_is(")") {
                true => Ok(inside),
                false => Err("a `)` is missing".to_owned()),
            };
        }
        let Some((word, rest)) = self.words.split_first() else {
            return Err("it ends where a flag is expected".to_owned());
        };
        let name = |c: char| c.is_alphanumeric() || "_.-".contains(c);
        if ["and", "or", ")"].contains(word) || !word.chars().all(name) {
            return Err(format!("`{word}` is not a flag"));
        }
        self.words = rest;
        Ok(When::Flag((*word).to_owned()))
    }
}
