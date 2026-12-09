// Casement's quick questions (H-196): the panel draws them only while the conversation is empty.
/** Casement's quick questions in the person's language: Spanish, Portuguese, or English for any other. */
export function quickQuestions(language: string): string[] {
  const lang = language.toLowerCase();
  if (lang.startsWith("es")) {
    return [
      "¿Qué dice esta página?",
      "¿Qué aplicaciones tengo abiertas?",
      "¿Qué me pide Agilize en los correos?",
      "Busca ofertas de trabajo para mí",
      "¿Qué hay en el cofre?",
      "¿Qué puedes hacer en Casement?",
    ];
  }
  if (lang.startsWith("pt")) {
    return [
      "O que diz esta página?",
      "Quais aplicativos estão abertos?",
      "O que a Agilize pede nos e-mails?",
      "Procure vagas de emprego para mim",
      "O que há no cofre?",
      "O que você pode fazer no Casement?",
    ];
  }
  return [
    "What does this page say?",
    "Which applications are open?",
    "What is Agilize asking for in the mail?",
    "Find job openings for me",
    "What is in the vault?",
    "What can you do in Casement?",
  ];
}
