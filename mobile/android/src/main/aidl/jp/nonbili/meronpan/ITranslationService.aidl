package jp.nonbili.meronpan;

// Copied from github.com/nonbili/meronpan. Keep the two the same, and only add methods at
// the end: the order is the wire format.
interface ITranslationService {
    /** Runs a request from companion/companion.go and returns its JSON reply. Blocks. */
    String call(String method, String payload);
}
